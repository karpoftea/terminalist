use crate::entities::label;
use crate::repositories::LabelRepository;
use crate::sync::SyncService;
use anyhow::Result;
use log::info;
use sea_orm::{ActiveValue, EntityTrait, IntoActiveModel};
use uuid::Uuid;

impl SyncService {
    /// Get all labels from local storage (fast)
    pub async fn get_labels(&self) -> Result<Vec<label::Model>> {
        let storage = self.storage.lock().await;
        LabelRepository::get_all(&storage.conn).await
    }

    /// Creates a new label via the remote backend and stores it locally.
    ///
    /// This method creates a label remotely and immediately stores it in local storage
    /// for instant UI updates. The label will be available in the UI without requiring
    /// a full sync operation.
    ///
    /// # Arguments
    /// * `name` - The name of the new label
    ///
    /// # Errors
    /// Returns an error if the backend call fails or local storage update fails
    pub async fn create_label(&self, name: &str) -> Result<()> {
        info!("Backend: Creating label '{}'", name);

        // Create label via backend using the CreateLabelArgs structure
        let label_args = crate::backend::CreateLabelArgs {
            name: name.to_string(),
            is_favorite: None,
            order_index: None, // appended at the end, like Todoist's own default
        };
        let api_label = self.get_backend().await?.create_label(label_args).await?;

        // Store the created label in local database immediately for UI refresh
        info!("Storage: Storing new label locally with ID {}", api_label.remote_id);
        let storage = self.storage.lock().await;

        let local_label = label::ActiveModel {
            uuid: ActiveValue::Set(Uuid::new_v4()),
            backend_uuid: ActiveValue::Set(self.backend_uuid),
            remote_id: ActiveValue::Set(api_label.remote_id),
            name: ActiveValue::Set(api_label.name),
            order_index: ActiveValue::Set(api_label.order_index),
            is_favorite: ActiveValue::Set(api_label.is_favorite),
            is_deleted: ActiveValue::Set(false),
        };

        use sea_orm::sea_query::OnConflict;
        let mut insert = label::Entity::insert(local_label);
        insert = insert.on_conflict(
            OnConflict::columns([label::Column::BackendUuid, label::Column::RemoteId])
                .update_columns([
                    label::Column::Name,
                    label::Column::OrderIndex,
                    label::Column::IsFavorite,
                    label::Column::IsDeleted,
                ])
                .to_owned(),
        );
        insert.exec(&storage.conn).await?;

        Ok(())
    }

    /// Update label content (name only for now)
    pub async fn update_label_content(&self, label_uuid: &Uuid, name: &str) -> Result<()> {
        info!("Backend: Updating label name for UUID {} to '{}'", label_uuid, name);

        // Look up the label's remote_id for backend call
        let remote_id = self.get_label_remote_id(label_uuid).await?;

        // Update label via backend using the UpdateLabelArgs structure
        let label_args = crate::backend::UpdateLabelArgs {
            name: Some(name.to_string()),
            is_favorite: None,
        };
        let _label = self.get_backend().await?.update_label(&remote_id, label_args).await?;

        // Update local storage immediately after successful backend call
        info!(
            "Storage: Updating local label name for UUID {} to '{}'",
            label_uuid, name
        );
        let storage = self.storage.lock().await;

        if let Some(label) = LabelRepository::get_by_id(&storage.conn, label_uuid).await? {
            let mut active_model: label::ActiveModel = label.into_active_model();
            active_model.name = ActiveValue::Set(name.to_string());
            LabelRepository::update(&storage.conn, active_model).await?;
        }

        Ok(())
    }

    /// Permanently deletes a label via the remote backend and marks it deleted locally.
    ///
    /// This method performs a hard delete of the label remotely, soft delete locally,
    /// matching `delete_task`: the row stays in local storage so the sidebar can mark
    /// it rather than simply dropping it, and the next sync removes it for good.
    ///
    /// # Arguments
    /// * `label_uuid` - The local UUID of the label to delete
    ///
    /// # Errors
    /// Returns an error if the backend call fails or local storage update fails
    pub async fn delete_label(&self, label_uuid: &Uuid) -> Result<()> {
        // Look up the label's remote_id for backend call
        let remote_id = self.get_label_remote_id(label_uuid).await?;

        // Delete label via backend
        self.get_backend().await?.delete_label(&remote_id).await?;

        // Then mark as deleted in local storage (soft deletion)
        let storage = self.storage.lock().await;

        if let Some(label) = LabelRepository::get_by_id(&storage.conn, label_uuid).await? {
            let mut active_model: label::ActiveModel = label.into_active_model();
            active_model.is_deleted = ActiveValue::Set(true);
            LabelRepository::update(&storage.conn, active_model).await?;
        }

        Ok(())
    }

    /// Restore a soft-deleted label via the remote backend and locally.
    ///
    /// Unlike `restore_task`, which recreates the task under a fresh UUID, this updates
    /// the existing row in place: `task_labels` cascades on a label's deletion, so
    /// replacing the row would silently drop every task-label link, and the sidebar
    /// selection is keyed on the label's UUID.
    ///
    /// # Errors
    /// Returns an error if the label is not cached locally, is not actually deleted,
    /// or the backend call fails.
    pub async fn restore_label(&self, label_uuid: &Uuid) -> Result<()> {
        let storage = self.storage.lock().await;
        let label = LabelRepository::get_by_id(&storage.conn, label_uuid)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Label not found in local storage: {}", label_uuid))?;

        if !label.is_deleted {
            return Err(anyhow::anyhow!("Label {} is not deleted", label_uuid));
        }

        drop(storage); // Release the lock before the API call

        // Recreate the label via backend; Todoist has no "undelete", so this is a new
        // remote object with a new remote_id. Ask for the position it used to occupy:
        // otherwise Todoist appends it at the end, which would slide it to the bottom
        // of the sidebar until the next sync (if even then — the remote order is what
        // the next sync reconciles against).
        let label_args = crate::backend::CreateLabelArgs {
            name: label.name.clone(),
            is_favorite: Some(label.is_favorite),
            order_index: Some(label.order_index),
        };
        let new_label = self.get_backend().await?.create_label(label_args).await?;

        let storage = self.storage.lock().await;
        // Keep the cached order_index rather than whatever the backend reports: Todoist's
        // response can renumber neighbours in ways the cache never sees, so trusting it
        // here would defeat the whole point of asking for the old slot above.
        let mut active_model: label::ActiveModel = label.into_active_model();
        active_model.remote_id = ActiveValue::Set(new_label.remote_id);
        active_model.name = ActiveValue::Set(new_label.name);
        active_model.is_favorite = ActiveValue::Set(new_label.is_favorite);
        active_model.is_deleted = ActiveValue::Set(false);
        LabelRepository::update(&storage.conn, active_model).await?;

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
    use crate::entities::{backend, task, task_label};
    use crate::storage::LocalStorage;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    use std::path::PathBuf;
    use std::sync::Arc;
    use tokio::sync::Mutex;

    /// A backend that reports a canned label back from `create_label` and panics on
    /// everything else: `restore_label` recreates the label through this call. The args
    /// it was called with land in `received_create_label_args`, shared with the test so
    /// it can check what position was requested.
    struct FakeBackend {
        reported: BackendLabel,
        received_create_label_args: Arc<std::sync::Mutex<Option<CreateLabelArgs>>>,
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
        async fn delete_task(&self, _remote_id: &str) -> Result<(), BackendError> {
            unimplemented!()
        }
        async fn complete_task(&self, _remote_id: &str) -> Result<(), BackendError> {
            unimplemented!()
        }
        async fn reopen_task(&self, _remote_id: &str) -> Result<(), BackendError> {
            unimplemented!()
        }
        async fn create_label(&self, args: CreateLabelArgs) -> Result<BackendLabel, BackendError> {
            *self.received_create_label_args.lock().unwrap() = Some(args.clone());
            Ok(self.reported.clone())
        }
        async fn update_label(&self, _remote_id: &str, _args: UpdateLabelArgs) -> Result<BackendLabel, BackendError> {
            unimplemented!()
        }
        async fn delete_label(&self, _remote_id: &str) -> Result<(), BackendError> {
            Ok(())
        }
    }

    /// A sync service over a throwaway database, with a soft-deleted label already linked
    /// to a task — `restore_label` must keep that link alive. The label is cached at
    /// `cached_order_index`, which a test can set apart from `reported`'s to tell a
    /// position the restore kept from one the backend merely echoed back.
    async fn test_service(
        label_name: &str,
        cached_order_index: i32,
        reported: BackendLabel,
    ) -> (
        PathBuf,
        Arc<Mutex<LocalStorage>>,
        SyncService,
        Uuid,
        Uuid,
        Arc<std::sync::Mutex<Option<CreateLabelArgs>>>,
    ) {
        let db_path = std::env::temp_dir().join(format!("terminalist-{label_name}-{}.db", Uuid::new_v4()));
        let storage = LocalStorage::new_at(db_path.clone()).await.unwrap();

        let backend_uuid = Uuid::new_v4();
        let project_uuid = Uuid::new_v4();
        let task_uuid = Uuid::new_v4();
        let label_uuid = Uuid::new_v4();

        backend::Entity::insert(backend::ActiveModel {
            uuid: ActiveValue::Set(backend_uuid),
            backend_type: ActiveValue::Set("test".to_string()),
            name: ActiveValue::Set("Test".to_string()),
            credentials: ActiveValue::Set("{}".to_string()),
        })
        .exec(&storage.conn)
        .await
        .unwrap();

        crate::entities::project::Entity::insert(crate::entities::project::ActiveModel {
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
            is_deleted: ActiveValue::Set(false),
        })
        .exec(&storage.conn)
        .await
        .unwrap();

        label::Entity::insert(label::ActiveModel {
            uuid: ActiveValue::Set(label_uuid),
            backend_uuid: ActiveValue::Set(backend_uuid),
            remote_id: ActiveValue::Set("l1".to_string()),
            name: ActiveValue::Set(label_name.to_string()),
            order_index: ActiveValue::Set(cached_order_index),
            is_favorite: ActiveValue::Set(false),
            is_deleted: ActiveValue::Set(true),
        })
        .exec(&storage.conn)
        .await
        .unwrap();

        task_label::Entity::insert(task_label::ActiveModel {
            task_uuid: ActiveValue::Set(task_uuid),
            label_uuid: ActiveValue::Set(label_uuid),
        })
        .exec(&storage.conn)
        .await
        .unwrap();

        let storage = Arc::new(Mutex::new(storage));
        let received_create_label_args = Arc::new(std::sync::Mutex::new(None));
        let service = SyncService::new_for_test_with_backend(
            storage.clone(),
            backend_uuid,
            Box::new(FakeBackend {
                reported,
                received_create_label_args: received_create_label_args.clone(),
            }),
        )
        .await;

        (
            db_path,
            storage,
            service,
            label_uuid,
            task_uuid,
            received_create_label_args,
        )
    }

    async fn teardown(db_path: PathBuf, storage: Arc<Mutex<LocalStorage>>) {
        storage.lock().await.conn.clone().close().await.unwrap();
        let _ = std::fs::remove_file(db_path);
    }

    fn reported_label(remote_id: &str, name: &str, order_index: i32) -> BackendLabel {
        BackendLabel {
            remote_id: remote_id.to_string(),
            name: name.to_string(),
            order_index,
            is_favorite: false,
        }
    }

    /// Restoring a label keeps its UUID (the row is updated in place, not replaced), clears
    /// `is_deleted`, and must not drop the `task_labels` link a replace-and-reinsert would
    /// cascade away.
    #[tokio::test]
    async fn restore_label_keeps_its_uuid_and_task_link() {
        let (db_path, storage, service, label_uuid, task_uuid, _received) =
            test_service("urgent", 3, reported_label("l1-new", "urgent", 3)).await;

        service.restore_label(&label_uuid).await.unwrap();

        let stored = LabelRepository::get_by_id(&storage.lock().await.conn, &label_uuid)
            .await
            .unwrap()
            .expect("label still cached under the same uuid");
        assert!(!stored.is_deleted, "restore must clear the deleted flag");
        assert_eq!(stored.remote_id, "l1-new", "the new remote_id from the backend");

        let links = task_label::Entity::find()
            .filter(task_label::Column::TaskUuid.eq(task_uuid))
            .all(&storage.lock().await.conn)
            .await
            .unwrap();
        assert_eq!(links.len(), 1, "the task-label link must survive the restore");
        assert_eq!(links[0].label_uuid, label_uuid);

        teardown(db_path, storage).await;
    }

    /// Restoring a label that is not actually deleted is a caller error, not a silent no-op.
    #[tokio::test]
    async fn restore_label_rejects_a_label_that_is_not_deleted() {
        let (db_path, storage, service, label_uuid, _task_uuid, _received) =
            test_service("urgent", 0, reported_label("l1-new", "urgent", 0)).await;

        {
            let conn = &storage.lock().await.conn;
            let mut active_model: label::ActiveModel = LabelRepository::get_by_id(conn, &label_uuid)
                .await
                .unwrap()
                .unwrap()
                .into_active_model();
            active_model.is_deleted = ActiveValue::Set(false);
            LabelRepository::update(conn, active_model).await.unwrap();
        }

        let result = service.restore_label(&label_uuid).await;
        assert!(result.is_err(), "restoring a live label must fail");

        teardown(db_path, storage).await;
    }

    /// Restoring a label keeps the position it used to occupy: it asks the backend to
    /// recreate it at the cached `order_index`, and does not let the backend's response
    /// (which may report a different slot, e.g. "appended at the end") overwrite it.
    #[tokio::test]
    async fn restore_label_keeps_its_cached_position() {
        // The backend reports a different order_index than the one cached locally,
        // simulating Todoist appending the recreated label at the end of the list.
        let (db_path, storage, service, label_uuid, _task_uuid, received) =
            test_service("urgent", 3, reported_label("l1-new", "urgent", 99)).await;

        service.restore_label(&label_uuid).await.unwrap();

        let requested_order = received.lock().unwrap().as_ref().expect("create_label was called").order_index;
        assert_eq!(
            requested_order,
            Some(3),
            "restore must ask the backend for the label's old position"
        );

        let stored = LabelRepository::get_by_id(&storage.lock().await.conn, &label_uuid)
            .await
            .unwrap()
            .expect("label still cached");
        assert_eq!(
            stored.order_index, 3,
            "the cached position must survive even though the backend reported a different one"
        );

        teardown(db_path, storage).await;
    }
}
