use crate::entities::project;
use crate::repositories::ProjectRepository;
use crate::sync::SyncService;
use anyhow::Result;
use log::warn;
use sea_orm::{ActiveValue, EntityTrait, IntoActiveModel};
use uuid::Uuid;

impl SyncService {
    /// Retrieves all projects from local storage.
    ///
    /// This method provides fast access to cached project data without making backend calls.
    /// Projects are sorted and ready for display in the UI.
    ///
    /// # Returns
    /// A vector of `project::Model` objects representing all available projects
    ///
    /// # Note
    /// As of 2025, Todoist allows free plan users to create more than 5 projects via the backend,
    /// but the GET /projects backend endpoint will only return the first 5 projects for free users.
    ///
    /// # Errors
    /// Returns an error if local storage access fails
    pub async fn get_projects(&self) -> Result<Vec<project::Model>> {
        let storage = self.storage.lock().await;
        ProjectRepository::get_all(&storage.conn).await
    }

    /// Creates a new project via the remote backend and stores it locally.
    ///
    /// This method creates a project remotely and immediately stores it in local storage
    /// for instant UI updates. The project will be available in the UI without requiring
    /// a full sync operation.
    ///
    /// # Arguments
    /// * `name` - The name of the new project
    /// * `parent_uuid` - Optional parent project UUID for creating sub-projects
    ///
    /// # Note
    /// As of 2025, Todoist allows free plan users to create more than 5 projects via the backend,
    /// but the GET /projects backend endpoint will only return the first 5 projects for free users.
    ///
    /// # Errors
    /// Returns an error if the backend call fails or local storage update fails
    pub async fn create_project(&self, name: &str, parent_uuid: Option<Uuid>) -> Result<()> {
        // Look up remote_id for parent project if provided
        let remote_parent_id = if let Some(uuid) = parent_uuid {
            Some(self.get_project_remote_id(&uuid).await?)
        } else {
            None
        };

        // Create project via backend using backend CreateProjectArgs
        let project_args = crate::backend::CreateProjectArgs {
            name: name.to_string(),
            parent_remote_id: remote_parent_id,
            is_favorite: None,
        };
        let backend_project = self.get_backend().await?.create_project(project_args).await?;

        // Store the created project in local database immediately for UI refresh
        let storage = self.storage.lock().await;

        // Upsert the project
        let local_project = project::ActiveModel {
            uuid: ActiveValue::Set(Uuid::new_v4()),
            backend_uuid: ActiveValue::Set(self.backend_uuid),
            remote_id: ActiveValue::Set(backend_project.remote_id),
            name: ActiveValue::Set(backend_project.name),
            is_favorite: ActiveValue::Set(backend_project.is_favorite),
            is_inbox_project: ActiveValue::Set(backend_project.is_inbox),
            order_index: ActiveValue::Set(backend_project.order_index),
            parent_uuid: ActiveValue::Set(parent_uuid),
            is_deleted: ActiveValue::Set(false),
        };

        use sea_orm::sea_query::OnConflict;
        let mut insert = project::Entity::insert(local_project);
        insert = insert.on_conflict(
            OnConflict::columns([project::Column::BackendUuid, project::Column::RemoteId])
                .update_columns([
                    project::Column::Name,
                    project::Column::IsFavorite,
                    project::Column::IsInboxProject,
                    project::Column::OrderIndex,
                    project::Column::IsDeleted,
                ])
                .to_owned(),
        );
        insert.exec(&storage.conn).await?;

        Ok(())
    }

    /// Update project content (name only for now)
    pub async fn update_project_content(&self, project_uuid: &Uuid, name: &str) -> Result<()> {
        // Look up the project's remote_id for backend call
        let remote_id = self.get_project_remote_id(project_uuid).await?;

        // Update project via backend using the UpdateProjectArgs structure
        let project_args = crate::backend::UpdateProjectArgs {
            name: Some(name.to_string()),
            is_favorite: None,
        };
        let _project = self.get_backend().await?.update_project(&remote_id, project_args).await?;

        // Update local storage immediately after successful backend call
        let storage = self.storage.lock().await;

        if let Some(project) = ProjectRepository::get_by_id(&storage.conn, project_uuid).await? {
            let mut active_model: project::ActiveModel = project.into_active_model();
            active_model.name = ActiveValue::Set(name.to_string());
            ProjectRepository::update(&storage.conn, active_model).await?;
        } else {
            warn!(
                "Local project with UUID {} not found after successful backend update.",
                project_uuid
            );
        }

        Ok(())
    }

    /// Permanently deletes a project via the remote backend and marks it deleted locally.
    ///
    /// This method performs a hard delete of the project remotely, soft delete locally,
    /// matching `delete_label`: the row stays in local storage so the sidebar can mark
    /// it rather than simply dropping it, and the next sync removes it for good. Dropping
    /// it immediately would also cascade onto its cached tasks and sections, and — if it
    /// had a parent — fail outright, since `parent_uuid`'s foreign key has no `on_delete`.
    ///
    /// # Arguments
    /// * `project_uuid` - The local UUID of the project to delete
    ///
    /// # Errors
    /// Returns an error if the backend call fails or local storage update fails
    pub async fn delete_project(&self, project_uuid: &Uuid) -> Result<()> {
        // Look up the project's remote_id for backend call
        let remote_id = self.get_project_remote_id(project_uuid).await?;

        // Delete project via backend
        self.get_backend().await?.delete_project(&remote_id).await?;

        // Then mark as deleted in local storage (soft deletion)
        let storage = self.storage.lock().await;

        if let Some(project) = ProjectRepository::get_by_id(&storage.conn, project_uuid).await? {
            let mut active_model: project::ActiveModel = project.into_active_model();
            active_model.is_deleted = ActiveValue::Set(true);
            ProjectRepository::update(&storage.conn, active_model).await?;
        } else {
            warn!(
                "Local project with UUID {} not found after successful backend deletion.",
                project_uuid
            );
        }

        Ok(())
    }

    /// Restore a soft-deleted project via the remote backend and locally.
    ///
    /// Unlike `restore_task`, which recreates the task under a fresh UUID, this updates
    /// the existing row in place: `tasks.project_uuid` and `sections.project_uuid` both
    /// cascade on a project's deletion, so replacing the row would silently drop every
    /// cached task and section under it, and the sidebar selection is keyed on the
    /// project's UUID.
    ///
    /// Todoist deletes a project's contents along with it, so the recreated project comes
    /// back empty; the cached tasks and sections survive locally until the next sync drops
    /// them, the same trade-off `restore_label` makes with `task_labels` links.
    ///
    /// # Errors
    /// Returns an error if the project is not cached locally, is not actually deleted,
    /// or the backend call fails.
    pub async fn restore_project(&self, project_uuid: &Uuid) -> Result<()> {
        let storage = self.storage.lock().await;
        let project = ProjectRepository::get_by_id(&storage.conn, project_uuid)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Project not found in local storage: {}", project_uuid))?;

        if !project.is_deleted {
            return Err(anyhow::anyhow!("Project {} is not deleted", project_uuid));
        }

        // Look up the parent's remote_id, if any, before dropping the lock for the API call.
        let remote_parent_id = if let Some(parent_uuid) = &project.parent_uuid {
            Some(ProjectRepository::get_remote_id(&storage.conn, parent_uuid).await?)
        } else {
            None
        };

        drop(storage); // Release the lock before the API call

        // Recreate the project via backend; Todoist has no "undelete", so this is a new
        // remote object with a new remote_id.
        let project_args = crate::backend::CreateProjectArgs {
            name: project.name.clone(),
            parent_remote_id: remote_parent_id,
            is_favorite: Some(project.is_favorite),
        };
        let new_project = self.get_backend().await?.create_project(project_args).await?;

        let storage = self.storage.lock().await;
        let mut active_model: project::ActiveModel = project.into_active_model();
        active_model.remote_id = ActiveValue::Set(new_project.remote_id);
        active_model.name = ActiveValue::Set(new_project.name);
        active_model.order_index = ActiveValue::Set(new_project.order_index);
        active_model.is_favorite = ActiveValue::Set(new_project.is_favorite);
        active_model.is_deleted = ActiveValue::Set(false);
        ProjectRepository::update(&storage.conn, active_model).await?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{
        Backend, BackendError, BackendLabel, BackendProject, BackendSection, BackendTask, CreateLabelArgs,
        CreateProjectArgs, CreateTaskArgs, UpdateLabelArgs, UpdateProjectArgs, UpdateTaskArgs,
    };
    use crate::entities::{backend, section, task};
    use crate::repositories::TaskRepository;
    use crate::storage::LocalStorage;
    use sea_orm::EntityTrait;
    use std::path::PathBuf;
    use std::sync::Arc;
    use tokio::sync::Mutex;

    /// A backend that reports a canned project back from `create_project` and panics on
    /// everything else: `restore_project` recreates the project through this call.
    struct FakeBackend {
        reported: BackendProject,
    }

    #[async_trait::async_trait]
    impl Backend for FakeBackend {
        async fn fetch_projects(&self) -> Result<Vec<BackendProject>, BackendError> {
            unimplemented!()
        }
        async fn fetch_tasks(&self) -> Result<Vec<BackendTask>, BackendError> {
            unimplemented!()
        }
        async fn fetch_labels(&self) -> Result<Vec<BackendLabel>, BackendError> {
            unimplemented!()
        }
        async fn fetch_sections(&self) -> Result<Vec<BackendSection>, BackendError> {
            unimplemented!()
        }
        async fn create_project(&self, _args: CreateProjectArgs) -> Result<BackendProject, BackendError> {
            Ok(self.reported.clone())
        }
        async fn update_project(
            &self,
            _remote_id: &str,
            _args: UpdateProjectArgs,
        ) -> Result<BackendProject, BackendError> {
            unimplemented!()
        }
        async fn delete_project(&self, _remote_id: &str) -> Result<(), BackendError> {
            Ok(())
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
        async fn delete_task(&self, _remote_id: &str) -> Result<(), BackendError> {
            unimplemented!()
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

    /// A sync service over a throwaway database, with a project that has a cached task, a
    /// cached section, and a subproject under it — `delete_project`/`restore_project` must
    /// keep all three alive rather than cascading them away.
    async fn test_service(
        project_name: &str,
        reported: BackendProject,
    ) -> (PathBuf, Arc<Mutex<LocalStorage>>, SyncService, Uuid, Uuid, Uuid, Uuid) {
        let db_path = std::env::temp_dir().join(format!("terminalist-{project_name}-{}.db", Uuid::new_v4()));
        let storage = LocalStorage::new_at(db_path.clone()).await.unwrap();

        let backend_uuid = Uuid::new_v4();
        let project_uuid = Uuid::new_v4();
        let subproject_uuid = Uuid::new_v4();
        let section_uuid = Uuid::new_v4();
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
            name: ActiveValue::Set(project_name.to_string()),
            is_favorite: ActiveValue::Set(false),
            is_inbox_project: ActiveValue::Set(false),
            order_index: ActiveValue::Set(0),
            parent_uuid: ActiveValue::Set(None),
            is_deleted: ActiveValue::Set(true),
        })
        .exec(&storage.conn)
        .await
        .unwrap();

        // A subproject under it: deleting the parent must not fail on this foreign key.
        project::Entity::insert(project::ActiveModel {
            uuid: ActiveValue::Set(subproject_uuid),
            backend_uuid: ActiveValue::Set(backend_uuid),
            remote_id: ActiveValue::Set("p2".to_string()),
            name: ActiveValue::Set("Subproject".to_string()),
            is_favorite: ActiveValue::Set(false),
            is_inbox_project: ActiveValue::Set(false),
            order_index: ActiveValue::Set(1),
            parent_uuid: ActiveValue::Set(Some(project_uuid)),
            is_deleted: ActiveValue::Set(false),
        })
        .exec(&storage.conn)
        .await
        .unwrap();

        section::Entity::insert(section::ActiveModel {
            uuid: ActiveValue::Set(section_uuid),
            backend_uuid: ActiveValue::Set(backend_uuid),
            remote_id: ActiveValue::Set("s1".to_string()),
            name: ActiveValue::Set("Section".to_string()),
            project_uuid: ActiveValue::Set(project_uuid),
            order_index: ActiveValue::Set(0),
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
            section_uuid: ActiveValue::Set(Some(section_uuid)),
            parent_uuid: ActiveValue::Set(None),
            priority: ActiveValue::Set(1),
            order_index: ActiveValue::Set(0),
            due_date: ActiveValue::Set(None),
            due_datetime: ActiveValue::Set(None),
            is_recurring: ActiveValue::Set(false),
            deadline: ActiveValue::Set(None),
            duration: ActiveValue::Set(None),
            is_completed: ActiveValue::Set(false),
            is_deleted: ActiveValue::Set(false),
        })
        .exec(&storage.conn)
        .await
        .unwrap();

        let storage = Arc::new(Mutex::new(storage));
        let service =
            SyncService::new_for_test_with_backend(storage.clone(), backend_uuid, Box::new(FakeBackend { reported }))
                .await;

        (
            db_path,
            storage,
            service,
            project_uuid,
            subproject_uuid,
            section_uuid,
            task_uuid,
        )
    }

    async fn teardown(db_path: PathBuf, storage: Arc<Mutex<LocalStorage>>) {
        storage.lock().await.conn.clone().close().await.unwrap();
        let _ = std::fs::remove_file(db_path);
    }

    fn reported_project(remote_id: &str, name: &str) -> BackendProject {
        BackendProject {
            remote_id: remote_id.to_string(),
            name: name.to_string(),
            is_favorite: false,
            is_inbox: false,
            order_index: 0,
            parent_remote_id: None,
        }
    }

    /// Before the fix, hard-deleting a project whose `parent_uuid` foreign key has no
    /// `on_delete` failed outright once it had a subproject, after the backend call had
    /// already succeeded. Soft deletion never touches the row, so the subproject's link
    /// cannot violate it.
    #[tokio::test]
    async fn delete_project_with_a_subproject_succeeds() {
        let (db_path, storage, service, project_uuid, subproject_uuid, _section_uuid, _task_uuid) =
            test_service("Parent", reported_project("p1-new", "Parent")).await;

        // Start live so `delete_project` exercises the mark-as-deleted path.
        {
            let conn = &storage.lock().await.conn;
            let mut active_model: project::ActiveModel = ProjectRepository::get_by_id(conn, &project_uuid)
                .await
                .unwrap()
                .unwrap()
                .into_active_model();
            active_model.is_deleted = ActiveValue::Set(false);
            ProjectRepository::update(conn, active_model).await.unwrap();
        }

        service.delete_project(&project_uuid).await.unwrap();

        let stored = ProjectRepository::get_by_id(&storage.lock().await.conn, &project_uuid)
            .await
            .unwrap()
            .expect("project stays cached, marked rather than dropped");
        assert!(stored.is_deleted);

        let subproject = ProjectRepository::get_by_id(&storage.lock().await.conn, &subproject_uuid)
            .await
            .unwrap()
            .expect("the subproject survives its parent being soft-deleted");
        assert_eq!(subproject.parent_uuid, Some(project_uuid));

        teardown(db_path, storage).await;
    }

    /// Restoring a project keeps its UUID (the row is updated in place, not replaced),
    /// clears `is_deleted`, and must not drop the cached task and section a
    /// replace-and-reinsert would cascade away.
    #[tokio::test]
    async fn restore_project_keeps_its_uuid_and_cached_contents() {
        let (db_path, storage, service, project_uuid, _subproject_uuid, section_uuid, task_uuid) =
            test_service("Parent", reported_project("p1-new", "Parent")).await;

        service.restore_project(&project_uuid).await.unwrap();

        let stored = ProjectRepository::get_by_id(&storage.lock().await.conn, &project_uuid)
            .await
            .unwrap()
            .expect("project still cached under the same uuid");
        assert!(!stored.is_deleted, "restore must clear the deleted flag");
        assert_eq!(stored.remote_id, "p1-new", "the new remote_id from the backend");

        let task = TaskRepository::get_by_id(&storage.lock().await.conn, &task_uuid)
            .await
            .unwrap()
            .expect("the cached task must survive the restore");
        assert_eq!(task.project_uuid, project_uuid);

        let section = section::Entity::find_by_id(section_uuid)
            .one(&storage.lock().await.conn)
            .await
            .unwrap()
            .expect("the cached section must survive the restore");
        assert_eq!(section.project_uuid, project_uuid);

        teardown(db_path, storage).await;
    }

    /// Restoring a project that is not actually deleted is a caller error, not a silent no-op.
    #[tokio::test]
    async fn restore_project_rejects_a_project_that_is_not_deleted() {
        let (db_path, storage, service, project_uuid, ..) =
            test_service("Parent", reported_project("p1-new", "Parent")).await;

        {
            let conn = &storage.lock().await.conn;
            let mut active_model: project::ActiveModel = ProjectRepository::get_by_id(conn, &project_uuid)
                .await
                .unwrap()
                .unwrap()
                .into_active_model();
            active_model.is_deleted = ActiveValue::Set(false);
            ProjectRepository::update(conn, active_model).await.unwrap();
        }

        let result = service.restore_project(&project_uuid).await;
        assert!(result.is_err(), "restoring a live project must fail");

        teardown(db_path, storage).await;
    }
}
