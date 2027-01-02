use crate::entities::task;
use crate::repositories::{ProjectRepository, TaskRepository};
use crate::sync::SyncService;
use crate::utils::datetime;
use anyhow::Result;
use sea_orm::{ActiveValue, EntityTrait, IntoActiveModel, TransactionTrait};
use uuid::Uuid;

impl SyncService {
    /// Retrieves all tasks for a specific project from local storage.
    ///
    /// # Arguments
    /// * `project_id` - The unique identifier of the project
    ///
    /// # Returns
    /// A vector of `task::Model` objects for the specified project
    ///
    /// # Errors
    /// Returns an error if local storage access fails
    pub async fn get_tasks_for_project(&self, project_id: &Uuid) -> Result<Vec<task::Model>> {
        let storage = self.storage.lock().await;
        TaskRepository::get_for_project(&storage.conn, project_id).await
    }

    /// Searches for tasks by content using database-level filtering.
    ///
    /// This method performs fast text search across task content using SQL LIKE queries.
    /// The search is case-insensitive and matches partial content.
    ///
    /// # Arguments
    /// * `query` - The search term to look for in task content
    ///
    /// # Returns
    /// A vector of `task::Model` objects matching the search criteria
    ///
    /// # Errors
    /// Returns an error if local storage access fails
    pub async fn search_tasks(&self, query: &str) -> Result<Vec<task::Model>> {
        let storage = self.storage.lock().await;
        TaskRepository::search(&storage.conn, query).await
    }

    /// Get tasks with a specific label from local storage (fast)
    pub async fn get_tasks_with_label(&self, label_id: Uuid) -> Result<Vec<task::Model>> {
        let storage = self.storage.lock().await;
        TaskRepository::get_with_label(&storage.conn, label_id).await
    }

    /// Retrieves tasks for the "Today" view with business logic.
    ///
    /// This method implements the UI business logic for the Today view by combining
    /// overdue tasks with tasks due today. Overdue tasks are shown first, followed
    /// by today's tasks.
    ///
    /// # Returns
    /// A vector of `task::Model` objects for the Today view, with overdue tasks first
    ///
    /// # Errors
    /// Returns an error if local storage access fails
    pub async fn get_tasks_for_today(&self) -> Result<Vec<task::Model>> {
        let storage = self.storage.lock().await;
        let today = datetime::format_today();
        TaskRepository::get_for_today(&storage.conn, &today).await
    }

    /// Retrieves tasks scheduled for tomorrow.
    ///
    /// This method returns only tasks that are specifically due tomorrow,
    /// without any additional business logic.
    ///
    /// # Returns
    /// A vector of `task::Model` objects due tomorrow
    ///
    /// # Errors
    /// Returns an error if local storage access fails
    pub async fn get_tasks_for_tomorrow(&self) -> Result<Vec<task::Model>> {
        let storage = self.storage.lock().await;
        let tomorrow = datetime::format_date_with_offset(1);
        TaskRepository::get_for_tomorrow(&storage.conn, &tomorrow).await
    }

    /// Retrieves tasks for the "Upcoming" view with business logic.
    ///
    /// This method implements the UI business logic for the Upcoming view by combining
    /// overdue tasks, today's tasks, and tasks due within the next 3 months.
    /// Tasks are ordered as: overdue → today → future (next 3 months).
    ///
    /// # Returns
    /// A vector of `task::Model` objects for the Upcoming view, properly ordered
    ///
    /// # Errors
    /// Returns an error if local storage access fails
    pub async fn get_tasks_for_upcoming(&self) -> Result<Vec<task::Model>> {
        let storage = self.storage.lock().await;
        let today = datetime::format_today();
        let three_months_later = datetime::format_date_with_offset(90);
        TaskRepository::get_for_upcoming(&storage.conn, &today, &three_months_later).await
    }

    /// Get a single task by ID from local storage (fast)
    pub async fn get_task_by_id(&self, task_id: &Uuid) -> Result<Option<task::Model>> {
        let storage = self.storage.lock().await;
        TaskRepository::get_by_id(&storage.conn, task_id).await
    }

    /// Creates a new task via the remote backend and stores it locally.
    ///
    /// This method creates a task remotely and immediately stores it in local storage
    /// for instant UI updates. The task will be available in the UI without requiring
    /// a full sync operation.
    ///
    /// # Arguments
    /// * `content` - The content/description of the new task
    /// * `description` - Optional task description (the longer note field, distinct
    ///   from `content`)
    /// * `project_uuid` - Optional local project UUID to assign the task to a specific project
    /// * `parent_uuid` - Optional local task UUID to create this task as a subtask of.
    ///   The caller is expected to pass the parent's own `project_uuid` here too, since
    ///   Todoist assigns a subtask to its parent's project regardless of what is sent.
    ///
    /// # Errors
    /// Returns an error if the backend call fails or local storage update fails
    pub async fn create_task(
        &self,
        content: &str,
        description: Option<String>,
        project_uuid: Option<Uuid>,
        parent_uuid: Option<Uuid>,
    ) -> Result<()> {
        // Look up remote_id for project and parent task, if provided
        let (remote_project_id, remote_parent_id) = {
            let storage = self.storage.lock().await;
            let project = if let Some(uuid) = project_uuid {
                Some(ProjectRepository::get_remote_id(&storage.conn, &uuid).await?)
            } else {
                None
            };
            let parent = if let Some(uuid) = parent_uuid {
                Some(TaskRepository::get_remote_id(&storage.conn, &uuid).await?)
            } else {
                None
            };
            (project, parent)
            // Lock is automatically dropped here when storage goes out of scope
        };

        // Create task via backend using backend CreateTaskArgs (lock is not held)
        let task_args = crate::backend::CreateTaskArgs {
            content: content.to_string(),
            description,
            // None means "no project" (Inbox); the backend maps the empty
            // sentinel to an omitted `project_id` API parameter.
            project_remote_id: remote_project_id.unwrap_or_default(),
            section_remote_id: None,
            parent_remote_id: remote_parent_id,
            priority: None,
            due_date: None,
            due_datetime: None,
            duration: None,
            labels: Vec::new(),
        };
        let backend_task = self.get_backend().await?.create_task(task_args).await?;

        // Store the created task in local database immediately for UI refresh
        let storage = self.storage.lock().await;
        let txn = storage.conn.begin().await?;

        // Look up local project UUID from remote project_id
        let project_uuid = Self::lookup_project_uuid(
            &txn,
            &self.backend_uuid,
            &backend_task.project_remote_id,
            "task creation",
        )
        .await?;

        // Look up local section UUID from remote section_id if present
        let section_uuid =
            Self::lookup_section_uuid(&txn, &self.backend_uuid, backend_task.section_remote_id.as_ref()).await?;

        // Look up local parent UUID from remote parent_id if present
        let parent_uuid = if let Some(remote_parent_id) = &backend_task.parent_remote_id {
            TaskRepository::get_by_remote_id(&txn, &self.backend_uuid, remote_parent_id)
                .await?
                .map(|t| t.uuid)
        } else {
            None
        };

        // The backend no longer reports a real order (Todoist API v1 dropped the field,
        // so `backend_task.order_index` is always 0), and `order_index` is otherwise
        // derived from snapshot position. Appending after the current last task keeps
        // a freshly created one at the bottom instead of jumping to the top; the next
        // sync renumbers it properly.
        let order_index = TaskRepository::get_max_order_index(&txn, &self.backend_uuid).await? + 1;

        let local_task = task::ActiveModel {
            uuid: ActiveValue::Set(Uuid::new_v4()),
            backend_uuid: ActiveValue::Set(self.backend_uuid),
            remote_id: ActiveValue::Set(backend_task.remote_id),
            content: ActiveValue::Set(backend_task.content),
            description: ActiveValue::Set(backend_task.description),
            project_uuid: ActiveValue::Set(project_uuid),
            section_uuid: ActiveValue::Set(section_uuid),
            parent_uuid: ActiveValue::Set(parent_uuid),
            priority: ActiveValue::Set(backend_task.priority),
            order_index: ActiveValue::Set(order_index),
            due_date: ActiveValue::Set(backend_task.due_date),
            due_datetime: ActiveValue::Set(backend_task.due_datetime),
            is_recurring: ActiveValue::Set(backend_task.is_recurring),
            deadline: ActiveValue::Set(backend_task.deadline),
            duration: ActiveValue::Set(backend_task.duration),
            is_completed: ActiveValue::Set(backend_task.is_completed),
            is_deleted: ActiveValue::Set(false),
        };

        use sea_orm::sea_query::OnConflict;
        let mut insert = task::Entity::insert(local_task);
        insert = insert.on_conflict(
            OnConflict::columns([task::Column::BackendUuid, task::Column::RemoteId])
                .update_columns([
                    task::Column::Content,
                    task::Column::Description,
                    task::Column::ProjectUuid,
                    task::Column::SectionUuid,
                    task::Column::ParentUuid,
                    task::Column::Priority,
                    task::Column::OrderIndex,
                    task::Column::DueDate,
                    task::Column::DueDatetime,
                    task::Column::IsRecurring,
                    task::Column::Deadline,
                    task::Column::Duration,
                    task::Column::IsCompleted,
                    task::Column::IsDeleted,
                ])
                .to_owned(),
        );
        insert.exec(&txn).await?;

        txn.commit().await?;

        Ok(())
    }

    /// Update a task's content and description.
    ///
    /// `description` follows the dialog's editing convention: `None` leaves the
    /// description untouched (the field was never the focus of this edit), `Some("")`
    /// is an explicit clear.
    pub async fn update_task_content(
        &self,
        task_uuid: &Uuid,
        content: &str,
        description: Option<String>,
    ) -> Result<()> {
        // Look up the task's remote_id for backend call
        let remote_id = self.get_task_remote_id(task_uuid).await?;

        // Update task via backend using the UpdateTaskArgs structure
        let task_args = crate::backend::UpdateTaskArgs {
            content: Some(content.to_string()),
            description: description.clone(),
            priority: None,
            due_date: None,
            due_datetime: None,
            duration: None,
            labels: None,
        };
        let _task = self.get_backend().await?.update_task(&remote_id, task_args).await?;

        // Update local storage immediately after successful backend call
        let storage = self.storage.lock().await;

        if let Some(task) = TaskRepository::get_by_id(&storage.conn, task_uuid).await? {
            let mut active_model: task::ActiveModel = task.into_active_model();
            active_model.content = ActiveValue::Set(content.to_string());
            if let Some(description) = description {
                active_model.description = ActiveValue::Set(Some(description));
            }
            TaskRepository::update(&storage.conn, active_model).await?;
        }

        Ok(())
    }

    /// Move a task to another project. The section is cleared: a section belongs
    /// to one project, so it cannot survive the move.
    pub async fn move_task(&self, task_uuid: &Uuid, project_uuid: &Uuid) -> Result<()> {
        let remote_id = self.get_task_remote_id(task_uuid).await?;
        let remote_project_id = self.get_project_remote_id(project_uuid).await?;

        self.get_backend().await?.move_task(&remote_id, &remote_project_id).await?;

        // Then update local storage
        let storage = self.storage.lock().await;

        if let Some(task) = TaskRepository::get_by_id(&storage.conn, task_uuid).await? {
            let mut active_model: task::ActiveModel = task.into_active_model();
            active_model.project_uuid = ActiveValue::Set(*project_uuid);
            active_model.section_uuid = ActiveValue::Set(None);
            TaskRepository::update(&storage.conn, active_model).await?;
        }

        Ok(())
    }

    /// Update task due date
    pub async fn update_task_due_date(&self, task_uuid: &Uuid, due_date: Option<&str>) -> Result<()> {
        // Look up the task's remote_id for backend call
        let remote_id = self.get_task_remote_id(task_uuid).await?;

        // Update task via backend using the UpdateTaskArgs structure
        let task_args = crate::backend::UpdateTaskArgs {
            content: None,
            description: None,
            priority: None,
            due_date: due_date.map(std::string::ToString::to_string),
            due_datetime: None,
            duration: None,
            labels: None,
        };
        let updated = self.get_backend().await?.update_task(&remote_id, task_args).await?;

        // Then update local storage
        let storage = self.storage.lock().await;

        if let Some(task) = TaskRepository::get_by_id(&storage.conn, task_uuid).await? {
            let mut active_model: task::ActiveModel = task.into_active_model();
            // The backend can normalize the date: Todoist drops the time from a date-only
            // update. Caching its answer keeps the list from rendering a time that is gone.
            active_model.due_date = ActiveValue::Set(updated.due_date);
            active_model.due_datetime = ActiveValue::Set(updated.due_datetime);
            TaskRepository::update(&storage.conn, active_model).await?;
        }

        Ok(())
    }

    /// Update task priority
    pub async fn update_task_priority(&self, task_uuid: &Uuid, priority: i32) -> Result<()> {
        // Look up the task's remote_id for backend call
        let remote_id = self.get_task_remote_id(task_uuid).await?;

        // Update task via backend using the UpdateTaskArgs structure
        let task_args = crate::backend::UpdateTaskArgs {
            content: None,
            description: None,
            priority: Some(priority),
            due_date: None,
            due_datetime: None,
            duration: None,
            labels: None,
        };
        let _task = self.get_backend().await?.update_task(&remote_id, task_args).await?;

        // Then update local storage
        let storage = self.storage.lock().await;

        if let Some(task) = TaskRepository::get_by_id(&storage.conn, task_uuid).await? {
            let mut active_model: task::ActiveModel = task.into_active_model();
            active_model.priority = ActiveValue::Set(priority);
            TaskRepository::update(&storage.conn, active_model).await?;
        }

        Ok(())
    }

    /// Marks a task as completed via the remote backend and removes it from local storage.
    ///
    /// This method completes the task remotely (which automatically handles subtasks)
    /// and removes it from local storage since completed tasks are not displayed in the UI.
    /// Subtasks are automatically deleted via database CASCADE constraints.
    ///
    /// # Arguments
    /// * `task_uuid` - The local UUID of the task to complete
    ///
    /// # Errors
    /// Returns an error if the backend call fails or local storage update fails
    pub async fn complete_task(&self, task_uuid: &Uuid) -> Result<()> {
        // Look up the task's remote_id for backend call
        let remote_id = self.get_task_remote_id(task_uuid).await?;

        // Complete the task via backend using remote_id (this handles subtasks automatically)
        self.get_backend().await?.complete_task(&remote_id).await?;

        // Then mark as completed in local storage (soft completion)
        let storage = self.storage.lock().await;

        if let Some(task) = TaskRepository::get_by_id(&storage.conn, task_uuid).await? {
            let mut active_model: task::ActiveModel = task.into_active_model();
            active_model.is_completed = ActiveValue::Set(true);
            TaskRepository::update(&storage.conn, active_model).await?;
        }

        Ok(())
    }

    /// Marks a task as deleted locally, without telling the backend yet.
    ///
    /// Deletion is deferred to the next sync (see `SyncService::push_pending_deletions`),
    /// which is what lets `restore_task` undo it by simply clearing the flag: nothing
    /// was sent to the backend for it to recreate. The row is never touched, so it
    /// keeps its place in the list instead of sorting to the bottom.
    ///
    /// # Arguments
    /// * `task_uuid` - The local UUID of the task to delete
    ///
    /// # Errors
    /// Returns an error if local storage access fails
    pub async fn delete_task(&self, task_uuid: &Uuid) -> Result<()> {
        let storage = self.storage.lock().await;

        if let Some(task) = TaskRepository::get_by_id(&storage.conn, task_uuid).await? {
            let mut active_model: task::ActiveModel = task.into_active_model();
            active_model.is_deleted = ActiveValue::Set(true);
            TaskRepository::update(&storage.conn, active_model).await?;
        }

        Ok(())
    }

    /// Restore a soft-deleted or completed task locally.
    ///
    /// For completed tasks, reopens them via the backend. For deleted tasks, the
    /// backend was never told about the deletion (see `delete_task`), so restoring
    /// is just clearing the local flag: no backend call, no new row, no jump to the
    /// bottom of the list.
    pub async fn restore_task(&self, task_id: &Uuid) -> Result<()> {
        // First, get the task from local storage to check its state
        let storage = self.storage.lock().await;
        let task = TaskRepository::get_by_id(&storage.conn, task_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Task not found in local storage: {}", task_id))?;

        if task.is_deleted {
            let mut active_model: task::ActiveModel = task.into_active_model();
            active_model.is_deleted = ActiveValue::Set(false);
            TaskRepository::update(&storage.conn, active_model).await?;
        } else {
            // For completed tasks, just reopen them
            let remote_id = task.remote_id.clone();
            drop(storage); // Release the lock before API call
            self.get_backend().await?.reopen_task(&remote_id).await?;

            // Clear local completion flag
            let storage = self.storage.lock().await;

            if let Some(task) = TaskRepository::get_by_id(&storage.conn, task_id).await? {
                let mut active_model: task::ActiveModel = task.into_active_model();
                active_model.is_completed = ActiveValue::Set(false);
                TaskRepository::update(&storage.conn, active_model).await?;
            }
        }

        Ok(())
    }

    /// Pushes every locally soft-deleted task to the backend.
    ///
    /// Called at the start of each sync, before the fetch: the snapshot that follows
    /// hard-deletes rows the backend no longer returns, which is what finally clears a
    /// task pushed here. A pending deletion has to actually reach the backend first, or
    /// the fetch would otherwise revive it (`store_tasks_batch` resets `is_deleted` on
    /// every row it touches).
    ///
    /// A task already gone from the backend (`BackendError::NotFound`) is treated as
    /// done. Any other error aborts here and leaves the flag set, so the deletion is
    /// retried on the next sync instead of being silently dropped.
    ///
    /// # Errors
    /// Returns an error if local storage access fails, or if the backend rejects a
    /// deletion for a reason other than the task already being gone.
    pub(crate) async fn push_pending_deletions(&self) -> Result<()> {
        let pending = {
            let storage = self.storage.lock().await;
            TaskRepository::get_pending_deletions(&storage.conn, &self.backend_uuid).await?
        };

        if pending.is_empty() {
            return Ok(());
        }

        let backend = self.get_backend().await?;
        for task in pending {
            match backend.delete_task(&task.remote_id).await {
                Ok(()) | Err(crate::backend::BackendError::NotFound(_)) => {}
                Err(e) => return Err(e.into()),
            }
        }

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
    use crate::entities::{backend, project};
    use crate::storage::LocalStorage;
    use sea_orm::EntityTrait;
    use std::path::PathBuf;
    use std::sync::Arc;
    use tokio::sync::Mutex;

    /// A backend that reports a canned task back from `update_task`, records every
    /// `delete_task` call and answers it with `delete_task_result`, and panics on
    /// anything else.
    struct FakeBackend {
        reported: BackendTask,
        delete_task_result: Arc<std::sync::Mutex<Vec<Result<(), BackendError>>>>,
        deleted_remote_ids: Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl FakeBackend {
        fn new(reported: BackendTask) -> Self {
            Self {
                reported,
                delete_task_result: Arc::new(std::sync::Mutex::new(Vec::new())),
                deleted_remote_ids: Arc::new(std::sync::Mutex::new(Vec::new())),
            }
        }
    }

    #[async_trait::async_trait]
    impl Backend for FakeBackend {
        async fn update_task(&self, _remote_id: &str, _args: UpdateTaskArgs) -> Result<BackendTask, BackendError> {
            Ok(self.reported.clone())
        }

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

        async fn move_task(&self, _remote_id: &str, _project_remote_id: &str) -> Result<(), BackendError> {
            unimplemented!()
        }

        async fn delete_task(&self, remote_id: &str) -> Result<(), BackendError> {
            self.deleted_remote_ids.lock().unwrap().push(remote_id.to_string());
            // Queued results are consumed in call order; an empty queue (the common case,
            // for tests that never configure one) defaults to success.
            let mut results = self.delete_task_result.lock().unwrap();
            if results.is_empty() {
                Ok(())
            } else {
                results.remove(0)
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

    fn reported_task(due_date: Option<&str>, due_datetime: Option<&str>) -> BackendTask {
        BackendTask {
            remote_id: "t1".to_string(),
            content: "Task".to_string(),
            description: None,
            project_remote_id: "p1".to_string(),
            section_remote_id: None,
            parent_remote_id: None,
            priority: 1,
            order_index: 0,
            due_date: due_date.map(str::to_string),
            due_datetime: due_datetime.map(str::to_string),
            is_recurring: false,
            deadline: None,
            duration: None,
            is_completed: false,
            labels: Vec::new(),
        }
    }

    /// A cached timed task plus a service whose backend answers `update_task` with `reported`.
    async fn test_service(
        label: &str,
        due_date: Option<&str>,
        due_datetime: Option<&str>,
        reported: BackendTask,
    ) -> (PathBuf, Arc<Mutex<LocalStorage>>, SyncService, Uuid) {
        let (db_path, storage, service, task_uuid, _deleted_remote_ids, _delete_task_result) =
            test_service_with_tracked_deletes(label, due_date, due_datetime, reported).await;
        (db_path, storage, service, task_uuid)
    }

    /// Same cached task as `test_service`, plus the `FakeBackend` handles needed to drive and
    /// observe `delete_task`: `deleted_remote_ids` records every call in order, and pushing
    /// results onto `delete_task_result` queues what the next calls answer with (unqueued
    /// calls default to success).
    async fn test_service_with_tracked_deletes(
        label: &str,
        due_date: Option<&str>,
        due_datetime: Option<&str>,
        reported: BackendTask,
    ) -> (
        PathBuf,
        Arc<Mutex<LocalStorage>>,
        SyncService,
        Uuid,
        Arc<std::sync::Mutex<Vec<String>>>,
        Arc<std::sync::Mutex<Vec<Result<(), BackendError>>>>,
    ) {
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
            due_date: ActiveValue::Set(due_date.map(str::to_string)),
            due_datetime: ActiveValue::Set(due_datetime.map(str::to_string)),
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
        let fake_backend = FakeBackend::new(reported);
        let deleted_remote_ids = fake_backend.deleted_remote_ids.clone();
        let delete_task_result = fake_backend.delete_task_result.clone();
        let service =
            SyncService::new_for_test_with_backend(storage.clone(), backend_uuid, Box::new(fake_backend)).await;

        (
            db_path,
            storage,
            service,
            task_uuid,
            deleted_remote_ids,
            delete_task_result,
        )
    }

    async fn teardown(db_path: PathBuf, storage: Arc<Mutex<LocalStorage>>) {
        storage.lock().await.conn.clone().close().await.unwrap();
        let _ = std::fs::remove_file(db_path);
    }

    /// Pressing `t` on a timed task moves it to today and Todoist drops the time. The cached
    /// row must drop it too, or the list keeps rendering the old timestamp.
    #[tokio::test]
    async fn changing_the_due_day_clears_the_cached_time() {
        let (db_path, storage, service, task_uuid) = test_service(
            "due-date-clears-time",
            Some("2026-11-20"),
            Some("2026-11-20T13:00:00"),
            reported_task(Some("2026-11-21"), None),
        )
        .await;

        service.update_task_due_date(&task_uuid, Some("2026-11-21")).await.unwrap();

        let stored = TaskRepository::get_by_id(&storage.lock().await.conn, &task_uuid)
            .await
            .unwrap()
            .expect("task is still cached");
        teardown(db_path, storage).await;

        assert_eq!(stored.due_date.as_deref(), Some("2026-11-21"));
        assert_eq!(
            stored.due_datetime, None,
            "a time the backend dropped must not survive in the cache"
        );
    }

    /// Whatever the backend reports after the update is what the cache must hold, time included.
    #[tokio::test]
    async fn cached_due_fields_come_from_the_backend_response() {
        let (db_path, storage, service, task_uuid) = test_service(
            "due-date-from-response",
            Some("2026-11-20"),
            Some("2026-11-20T13:00:00"),
            reported_task(Some("2026-11-21"), Some("2026-11-21T09:30:00")),
        )
        .await;

        service.update_task_due_date(&task_uuid, Some("2026-11-21")).await.unwrap();

        let stored = TaskRepository::get_by_id(&storage.lock().await.conn, &task_uuid)
            .await
            .unwrap()
            .expect("task is still cached");
        teardown(db_path, storage).await;

        assert_eq!(stored.due_date.as_deref(), Some("2026-11-21"));
        assert_eq!(stored.due_datetime.as_deref(), Some("2026-11-21T09:30:00"));
    }

    /// `update_task_content(_, _, None)` leaves the cached description untouched - the
    /// dialog sends `None` when the user never touched that field.
    #[tokio::test]
    async fn update_task_content_with_no_description_leaves_it_untouched() {
        let (db_path, storage, service, task_uuid) =
            test_service("update-content-no-description", None, None, reported_task(None, None)).await;

        // Give the cached task a description to start with.
        {
            let conn = &storage.lock().await.conn;
            let task = TaskRepository::get_by_id(conn, &task_uuid).await.unwrap().unwrap();
            let mut active_model: task::ActiveModel = task.into_active_model();
            active_model.description = ActiveValue::Set(Some("Existing note".to_string()));
            TaskRepository::update(conn, active_model).await.unwrap();
        }

        service.update_task_content(&task_uuid, "New content", None).await.unwrap();

        let stored = TaskRepository::get_by_id(&storage.lock().await.conn, &task_uuid)
            .await
            .unwrap()
            .expect("task is still cached");
        teardown(db_path, storage).await;

        assert_eq!(stored.content, "New content");
        assert_eq!(
            stored.description.as_deref(),
            Some("Existing note"),
            "None must leave an existing description alone"
        );
    }

    /// `update_task_content(_, _, Some(""))` is an explicit clear, distinct from `None`.
    #[tokio::test]
    async fn update_task_content_with_empty_description_clears_it() {
        let (db_path, storage, service, task_uuid) = test_service(
            "update-content-clear-description",
            None,
            None,
            reported_task(None, None),
        )
        .await;

        {
            let conn = &storage.lock().await.conn;
            let task = TaskRepository::get_by_id(conn, &task_uuid).await.unwrap().unwrap();
            let mut active_model: task::ActiveModel = task.into_active_model();
            active_model.description = ActiveValue::Set(Some("Existing note".to_string()));
            TaskRepository::update(conn, active_model).await.unwrap();
        }

        service
            .update_task_content(&task_uuid, "New content", Some(String::new()))
            .await
            .unwrap();

        let stored = TaskRepository::get_by_id(&storage.lock().await.conn, &task_uuid)
            .await
            .unwrap()
            .expect("task is still cached");
        teardown(db_path, storage).await;

        assert_eq!(stored.description.as_deref(), Some(""));
    }

    /// `delete_task` is local-only: the backend hears about it only on the next sync, via
    /// `push_pending_deletions`.
    #[tokio::test]
    async fn delete_task_does_not_call_the_backend() {
        let (db_path, storage, service, task_uuid, deleted_remote_ids, _delete_task_result) =
            test_service_with_tracked_deletes("delete-local-only", None, None, reported_task(None, None)).await;

        service.delete_task(&task_uuid).await.unwrap();

        let stored = TaskRepository::get_by_id(&storage.lock().await.conn, &task_uuid)
            .await
            .unwrap()
            .expect("a soft-deleted task stays cached");
        teardown(db_path, storage).await;

        assert!(stored.is_deleted, "delete_task must mark the row, not skip it");
        assert!(
            deleted_remote_ids.lock().unwrap().is_empty(),
            "delete_task must not reach the backend"
        );
    }

    /// Restoring a deleted task is a local flag flip: the backend was never told about the
    /// deletion, so there is nothing to recreate. `order_index` proves the row was updated in
    /// place rather than replaced, which is what keeps it from jumping in the list.
    #[tokio::test]
    async fn restore_task_clears_the_flag_without_touching_the_backend() {
        let (db_path, storage, service, task_uuid) =
            test_service("restore-local-only", None, None, reported_task(None, None)).await;

        service.delete_task(&task_uuid).await.unwrap();
        service.restore_task(&task_uuid).await.unwrap();

        let stored = TaskRepository::get_by_id(&storage.lock().await.conn, &task_uuid)
            .await
            .unwrap()
            .expect("task is still cached");
        teardown(db_path, storage).await;

        assert!(!stored.is_deleted, "restore must clear the deleted flag");
        assert_eq!(stored.order_index, 0, "the row must be updated, not replaced");
    }

    /// A task soft-deleted locally gets pushed to the backend on the next sync.
    #[tokio::test]
    async fn push_pending_deletions_sends_soft_deleted_tasks_to_the_backend() {
        let (db_path, storage, service, task_uuid, deleted_remote_ids, _delete_task_result) =
            test_service_with_tracked_deletes("push-pending", None, None, reported_task(None, None)).await;

        service.delete_task(&task_uuid).await.unwrap();
        service.push_pending_deletions().await.unwrap();

        teardown(db_path, storage).await;

        assert_eq!(*deleted_remote_ids.lock().unwrap(), vec!["t1".to_string()]);
    }

    /// A task the backend already forgot about is not an error: the deletion already
    /// happened, one way or another.
    #[tokio::test]
    async fn push_pending_deletions_treats_not_found_as_success() {
        let (db_path, storage, service, task_uuid, _deleted_remote_ids, delete_task_result) =
            test_service_with_tracked_deletes("push-pending-not-found", None, None, reported_task(None, None)).await;
        delete_task_result
            .lock()
            .unwrap()
            .push(Err(BackendError::NotFound("gone".to_string())));

        service.delete_task(&task_uuid).await.unwrap();
        service.push_pending_deletions().await.unwrap();

        teardown(db_path, storage).await;
    }

    /// A backend failure other than "not found" must leave the flag set rather than let the
    /// deletion be silently dropped: the next sync's fetch would otherwise revive the row
    /// (`store_tasks_batch` resets `is_deleted` on every task it touches) before anyone told
    /// the backend about it.
    #[tokio::test]
    async fn push_pending_deletions_keeps_the_flag_when_the_backend_rejects_it() {
        let (db_path, storage, service, task_uuid, _deleted_remote_ids, delete_task_result) =
            test_service_with_tracked_deletes("push-pending-error", None, None, reported_task(None, None)).await;
        delete_task_result
            .lock()
            .unwrap()
            .push(Err(BackendError::Network("offline".to_string())));

        service.delete_task(&task_uuid).await.unwrap();
        let result = service.push_pending_deletions().await;

        let stored = TaskRepository::get_by_id(&storage.lock().await.conn, &task_uuid)
            .await
            .unwrap()
            .expect("task is still cached");
        teardown(db_path, storage).await;

        assert!(
            result.is_err(),
            "a backend error other than NotFound must fail the push"
        );
        assert!(
            stored.is_deleted,
            "the flag must survive a failed push, ready for the next retry"
        );
    }
}
