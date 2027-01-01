//! Synchronization service module for the terminalist application.
//!
//! This module provides the [`SyncService`] struct which handles data synchronization
//! between remote task management backends and local storage. It manages tasks, projects,
//! labels, and sections, providing both read and write operations with proper error handling
//! and logging.
//!
//! The sync service acts as the main data layer for the application, offering:
//! - Fast local data access for UI operations
//! - Background synchronization with remote backends (Todoist, etc.)
//! - CRUD operations for tasks, projects, and labels
//! - Business logic for special views (Today, Tomorrow, Upcoming)

pub(crate) mod labels;
pub(crate) mod projects;
pub(crate) mod sections;
pub mod storage;
pub(crate) mod tasks;

use anyhow::Result;
use log::{error, info};
use std::sync::Arc;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::storage::LocalStorage;

/// Service that manages data synchronization between remote backends and local storage.
///
/// The `SyncService` acts as the primary data access layer for the application,
/// providing both fast local data retrieval and background synchronization with
/// remote task management backends. It handles all CRUD operations for tasks, projects,
/// labels, and sections while maintaining data consistency between local and remote storage.
///
/// The service uses the backend abstraction layer to support multiple task management
/// services (currently Todoist, with support for more backends planned).
///
/// # Features
/// - Backend-agnostic architecture via trait abstraction
/// - Thread-safe operations using Arc<Mutex<>>
/// - Prevents concurrent sync operations
/// - Provides immediate UI updates after create/update operations
/// - Handles business logic for special views (Today, Tomorrow, Upcoming)
/// - Optional logging support for debugging and monitoring
///
/// # Example
/// ```rust,no_run
/// use terminalist::sync::SyncService;
/// use terminalist::backend_registry::BackendRegistry;
/// use terminalist::storage::LocalStorage;
/// use std::sync::Arc;
/// use tokio::sync::Mutex;
///
/// # async fn example() -> anyhow::Result<()> {
/// let storage = Arc::new(Mutex::new(LocalStorage::new(false).await?));
/// let backend_registry = Arc::new(BackendRegistry::new(storage));
/// // ... initialize and load backends ...
/// # let backend_uuid = uuid::Uuid::new_v4();
/// let sync_service = SyncService::new(backend_registry, backend_uuid, false).await?;
///
/// // Sync data from remote backend
/// sync_service.sync().await?;
///
/// // Get projects from local storage (fast)
/// let projects = sync_service.get_projects().await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct SyncService {
    backend_registry: Arc<crate::backend_registry::BackendRegistry>,
    backend_uuid: Uuid,
    storage: Arc<Mutex<LocalStorage>>,
    sync_in_progress: Arc<Mutex<bool>>,
    debug_mode: bool,
}

/// Represents the current status of a synchronization operation.
///
/// This enum is used to communicate the state of sync operations to the UI,
/// allowing for proper status indicators and error handling.
#[derive(Debug, Clone)]
pub enum SyncStatus {
    /// A sync operation is currently in progress
    InProgress,
    /// The last sync operation completed successfully
    Success,
    /// The last sync operation failed with an error
    Error {
        /// Human-readable error message describing what went wrong
        message: String,
    },
}

impl SyncService {
    #[doc(hidden)]
    pub fn new_for_test(storage: Arc<Mutex<LocalStorage>>, backend_uuid: Uuid) -> Self {
        Self {
            backend_registry: Arc::new(crate::backend_registry::BackendRegistry::new(storage.clone())),
            backend_uuid,
            storage,
            sync_in_progress: Arc::new(Mutex::new(false)),
            debug_mode: false,
        }
    }

    /// Test-only: a service wired to a backend instance built by the test.
    #[cfg(test)]
    pub(crate) async fn new_for_test_with_backend(
        storage: Arc<Mutex<LocalStorage>>,
        backend_uuid: Uuid,
        backend: Box<dyn crate::backend::Backend>,
    ) -> Self {
        let service = Self::new_for_test(storage, backend_uuid);
        service.backend_registry.insert_for_test(backend_uuid, backend).await;
        service
    }

    /// Creates a new `SyncService` instance with the provided backend registry.
    ///
    /// This creates a sync service that manages synchronization for a specific backend.
    /// The backend instance is retrieved from the registry on-demand.
    ///
    /// # Arguments
    /// * `backend_registry` - Shared backend registry instance
    /// * `backend_uuid` - UUID of the backend this service will manage
    /// * `debug_mode` - Whether to enable debug mode for local storage
    ///
    /// # Returns
    /// A new `SyncService` instance ready for use
    ///
    /// # Errors
    /// Returns an error if the backend UUID is not found in the registry
    pub async fn new(
        backend_registry: Arc<crate::backend_registry::BackendRegistry>,
        backend_uuid: Uuid,
        debug_mode: bool,
    ) -> Result<Self> {
        // Verify backend exists
        backend_registry.get_backend(&backend_uuid).await?;

        let storage = backend_registry.storage();

        Ok(Self {
            backend_registry,
            backend_uuid,
            storage,
            sync_in_progress: Arc::new(Mutex::new(false)),
            debug_mode,
        })
    }

    /// Helper to get the current backend instance from the registry.
    async fn get_backend(&self) -> Result<Arc<Box<dyn crate::backend::Backend>>> {
        self.backend_registry.get_backend(&self.backend_uuid).await
    }

    /// Returns whether debug mode is enabled.
    ///
    /// This is used to enable debug-only features like local data refresh.
    pub fn is_debug_mode(&self) -> bool {
        self.debug_mode
    }

    /// Performs a full synchronization with the remote backend.
    ///
    /// This method fetches all projects, tasks, labels, and sections from the remote backend
    /// and stores them in local storage. It ensures that only one sync operation can run
    /// at a time to prevent data corruption and resource conflicts.
    ///
    /// The sync process includes:
    /// 1. Fetching projects, tasks, labels, and sections from the remote backend
    /// 2. Storing all data in local storage with proper ordering
    /// 3. Handling backend errors gracefully with detailed error messages
    /// 4. Providing progress logging for debugging and monitoring
    ///
    /// # Returns
    /// A `SyncStatus` indicating the result of the sync operation
    ///
    /// # Errors
    /// Returns `SyncStatus::Error` if any part of the sync process fails
    pub async fn sync(&self) -> Result<SyncStatus> {
        // Check if sync is already in progress and acquire lock
        let mut sync_guard = self.sync_in_progress.lock().await;
        if *sync_guard {
            return Ok(SyncStatus::InProgress);
        }
        *sync_guard = true;

        // Release the lock before performing sync to avoid holding it during the long operation
        drop(sync_guard);

        let result = self.perform_sync().await;

        // Release sync lock
        {
            let mut sync_guard = self.sync_in_progress.lock().await;
            *sync_guard = false;
        }

        result
    }

    /// Internal sync implementation
    async fn perform_sync(&self) -> Result<SyncStatus> {
        info!("🔄 Starting sync process...");

        // Tell the backend about tasks deleted locally since the last sync, before
        // fetching: the fetch below is a full snapshot, and store_tasks_batch resets
        // is_deleted on every row it touches, so a pending deletion not yet pushed
        // would otherwise come back to life the moment the fetch lands.
        if let Err(e) = self.push_pending_deletions().await {
            error!("❌ Failed to push pending task deletions: {e}");
            return Ok(SyncStatus::Error {
                message: format!("Failed to push pending task deletions: {e}"),
            });
        }

        // One backend, four requests in flight at once. Each arm below keeps its own error
        // handling, sections included: it degrades to an empty Vec instead of failing the sync.
        let backend = self.get_backend().await?;
        let (projects, tasks, labels, sections) = tokio::join!(
            backend.fetch_projects(),
            backend.fetch_tasks(),
            backend.fetch_labels(),
            backend.fetch_sections(),
        );

        let projects = match projects {
            Ok(projects) => {
                info!("✅ Fetched {} projects from backend", projects.len());
                projects
            }
            Err(e) => {
                error!("❌ Failed to fetch projects: {e}");
                return Ok(SyncStatus::Error {
                    message: format!("Failed to fetch projects: {e}"),
                });
            }
        };

        let tasks = match tasks {
            Ok(tasks) => {
                info!("✅ Fetched {} tasks from backend", tasks.len());
                tasks
            }
            Err(e) => {
                error!("❌ Failed to fetch tasks: {e}");
                return Ok(SyncStatus::Error {
                    message: format!("Failed to fetch tasks: {e}"),
                });
            }
        };

        let labels = match labels {
            Ok(labels) => {
                info!("✅ Fetched {} labels from backend", labels.len());
                labels
            }
            Err(e) => {
                error!("❌ Failed to fetch labels: {e}");
                return Ok(SyncStatus::Error {
                    message: format!("Failed to fetch labels: {e}"),
                });
            }
        };

        let sections = match sections {
            Ok(sections) => {
                info!("✅ Fetched {} sections from backend", sections.len());
                sections
            }
            Err(e) => {
                error!("❌ Failed to fetch sections: {e}");
                info!("⚠️  Skipping sections sync due to backend compatibility issue");
                // For now, skip sections sync and continue with other data
                Vec::new()
            }
        };

        // Store in local database
        {
            let storage = self.storage.lock().await;
            info!("💾 Storing data in local database...");

            if let Err(e) = self.store_snapshot(&storage, &projects, &labels, &sections, &tasks).await {
                error!("❌ Failed to refresh local cache: {e:#}");
                return Ok(SyncStatus::Error {
                    message: format!("Failed to refresh local cache: {e:#}"),
                });
            }
            info!("✅ Refreshed local cache transactionally");
        }

        Ok(SyncStatus::Success)
    }

    /// Forces a full synchronization with the remote backend, bypassing any checks (e.g., last sync time).
    ///
    /// This method is intended for situations where an immediate and complete synchronization
    /// is required, regardless of when the last sync occurred or whether changes are detected.
    /// Currently, it defers to the `sync` method, but it is designed for future enhancements
    /// where it might, for example, clear local cache before syncing or bypass rate limiting logic.
    ///
    /// # Returns
    /// A `SyncStatus` indicating the result of the force sync operation.
    ///
    /// # Errors
    /// Returns `SyncStatus::Error` if any part of the sync process fails.
    pub async fn force_sync(&self) -> Result<SyncStatus> {
        self.sync().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{
        Backend, BackendError, BackendLabel, BackendProject, BackendSection, BackendTask, CreateLabelArgs,
        CreateProjectArgs, CreateTaskArgs, UpdateLabelArgs, UpdateProjectArgs, UpdateTaskArgs,
    };
    use crate::entities::{backend, project, task};
    use crate::repositories::TaskRepository;
    use sea_orm::{ActiveValue, EntityTrait};
    use std::path::PathBuf;

    /// A backend with empty fetches, whose `delete_task` answers with
    /// `delete_task_result` (success by default) and records every call.
    struct FakeBackend {
        delete_task_result: std::sync::Mutex<Option<Result<(), BackendError>>>,
        deleted_remote_ids: std::sync::Mutex<Vec<String>>,
    }

    impl FakeBackend {
        fn new() -> Self {
            Self {
                delete_task_result: std::sync::Mutex::new(None),
                deleted_remote_ids: std::sync::Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait::async_trait]
    impl Backend for FakeBackend {
        async fn fetch_projects(&self) -> Result<Vec<BackendProject>, BackendError> {
            Ok(Vec::new())
        }
        async fn fetch_tasks(&self) -> Result<Vec<BackendTask>, BackendError> {
            Ok(Vec::new())
        }
        async fn fetch_labels(&self) -> Result<Vec<BackendLabel>, BackendError> {
            Ok(Vec::new())
        }
        async fn fetch_sections(&self) -> Result<Vec<BackendSection>, BackendError> {
            Ok(Vec::new())
        }
        async fn create_project(&self, _args: CreateProjectArgs) -> Result<BackendProject, BackendError> {
            unimplemented!()
        }
        async fn update_project(
            &self,
            _remote_id: &str,
            _args: UpdateProjectArgs,
        ) -> Result<BackendProject, BackendError> {
            unimplemented!()
        }
        async fn delete_project(&self, _remote_id: &str) -> Result<(), BackendError> {
            unimplemented!()
        }
        async fn create_task(&self, _args: CreateTaskArgs) -> Result<BackendTask, BackendError> {
            unimplemented!()
        }
        async fn update_task(&self, _remote_id: &str, _args: UpdateTaskArgs) -> Result<BackendTask, BackendError> {
            unimplemented!()
        }
        async fn move_task(&self, _remote_id: &str, _project_remote_id: &str) -> Result<(), BackendError> {
            unimplemented!()
        }
        async fn delete_task(&self, remote_id: &str) -> Result<(), BackendError> {
            self.deleted_remote_ids.lock().unwrap().push(remote_id.to_string());
            match self.delete_task_result.lock().unwrap().take() {
                Some(result) => result,
                None => Ok(()),
            }
        }
        async fn complete_task(&self, _remote_id: &str) -> Result<(), BackendError> {
            unimplemented!()
        }
        async fn reopen_task(&self, _remote_id: &str) -> Result<(), BackendError> {
            unimplemented!()
        }
        async fn create_label(&self, _args: CreateLabelArgs) -> Result<BackendLabel, BackendError> {
            unimplemented!()
        }
        async fn update_label(&self, _remote_id: &str, _args: UpdateLabelArgs) -> Result<BackendLabel, BackendError> {
            unimplemented!()
        }
        async fn delete_label(&self, _remote_id: &str) -> Result<(), BackendError> {
            unimplemented!()
        }
    }

    /// A sync service over a throwaway database, with one project and one task already
    /// cached, wired to a `FakeBackend` whose `delete_task` answers with `delete_task_result`.
    async fn test_service(
        label: &str,
        delete_task_result: Option<Result<(), BackendError>>,
    ) -> (PathBuf, Arc<Mutex<LocalStorage>>, SyncService, Uuid) {
        let db_path = std::env::temp_dir().join(format!("terminalist-{label}-{}.db", Uuid::new_v4()));
        let storage = LocalStorage::new_at(db_path.clone()).await.unwrap();

        let backend_uuid = Uuid::new_v4();
        let project_uuid = Uuid::new_v4();
        let task_uuid = Uuid::new_v4();

        backend::Entity::insert(backend::ActiveModel {
            uuid: ActiveValue::Set(backend_uuid),
            backend_type: ActiveValue::Set("test".to_string()),
            name: ActiveValue::Set("Test".to_string()),
            credentials: ActiveValue::Set("{}".to_string()),
        })
        .exec(&storage.conn)
        .await
        .unwrap();

        project::Entity::insert(project::ActiveModel {
            uuid: ActiveValue::Set(project_uuid),
            backend_uuid: ActiveValue::Set(backend_uuid),
            remote_id: ActiveValue::Set("p1".to_string()),
            name: ActiveValue::Set("Project".to_string()),
            is_favorite: ActiveValue::Set(false),
            is_inbox_project: ActiveValue::Set(false),
            order_index: ActiveValue::Set(0),
            parent_uuid: ActiveValue::Set(None),
            is_deleted: ActiveValue::Set(false),
        })
        .exec(&storage.conn)
        .await
        .unwrap();

        task::Entity::insert(task::ActiveModel {
            uuid: ActiveValue::Set(task_uuid),
            backend_uuid: ActiveValue::Set(backend_uuid),
            remote_id: ActiveValue::Set("t1".to_string()),
            content: ActiveValue::Set("Task".to_string()),
            description: ActiveValue::Set(None),
            project_uuid: ActiveValue::Set(project_uuid),
            section_uuid: ActiveValue::Set(None),
            parent_uuid: ActiveValue::Set(None),
            priority: ActiveValue::Set(1),
            order_index: ActiveValue::Set(0),
            due_date: ActiveValue::Set(None),
            due_datetime: ActiveValue::Set(None),
            is_recurring: ActiveValue::Set(false),
            deadline: ActiveValue::Set(None),
            duration: ActiveValue::Set(None),
            is_completed: ActiveValue::Set(false),
            is_deleted: ActiveValue::Set(true),
        })
        .exec(&storage.conn)
        .await
        .unwrap();

        let storage = Arc::new(Mutex::new(storage));
        let fake_backend = FakeBackend::new();
        *fake_backend.delete_task_result.lock().unwrap() = delete_task_result;
        let service =
            SyncService::new_for_test_with_backend(storage.clone(), backend_uuid, Box::new(fake_backend)).await;

        (db_path, storage, service, task_uuid)
    }

    async fn teardown(db_path: PathBuf, storage: Arc<Mutex<LocalStorage>>) {
        storage.lock().await.conn.clone().close().await.unwrap();
        let _ = std::fs::remove_file(db_path);
    }

    /// A pending deletion pushed successfully lets the rest of the sync proceed, and the
    /// (now backend-less) task is gone from the next fetch, so the snapshot drops the row.
    #[tokio::test]
    async fn sync_pushes_pending_deletions_then_proceeds() {
        let (db_path, storage, service, task_uuid) = test_service("sync-pushes-deletions", None).await;

        let status = service.sync().await.unwrap();
        assert!(matches!(status, SyncStatus::Success));

        let stored = TaskRepository::get_by_id(&storage.lock().await.conn, &task_uuid).await.unwrap();
        teardown(db_path, storage).await;

        assert!(
            stored.is_none(),
            "a deletion pushed and then absent from the fetch must be dropped by the snapshot"
        );
    }

    /// A backend failure pushing a pending deletion aborts the sync before the fetch, so
    /// store_tasks_batch never gets the chance to reset is_deleted back to false.
    #[tokio::test]
    async fn sync_aborts_when_a_pending_deletion_fails_to_push() {
        let (db_path, storage, service, task_uuid) = test_service(
            "sync-aborts-on-failed-delete",
            Some(Err(BackendError::Network("offline".to_string()))),
        )
        .await;

        let status = service.sync().await.unwrap();
        assert!(matches!(status, SyncStatus::Error { .. }));

        let stored = TaskRepository::get_by_id(&storage.lock().await.conn, &task_uuid)
            .await
            .unwrap()
            .expect("task is still cached");
        teardown(db_path, storage).await;

        assert!(
            stored.is_deleted,
            "the flag must survive so the deletion is retried on the next sync"
        );
    }
}
