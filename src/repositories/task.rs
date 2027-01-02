//! Task repository for database operations.

use anyhow::Result;
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, ExprTrait, QueryFilter, QueryOrder, QuerySelect, QueryTrait};
use uuid::Uuid;

use crate::entities::{task, task_label};

/// Repository for task-related database operations.
pub struct TaskRepository;

impl TaskRepository {
    /// Look up remote_id from local task UUID.
    pub async fn get_remote_id<C>(conn: &C, uuid: &Uuid) -> Result<String>
    where
        C: ConnectionTrait,
    {
        task::Entity::find()
            .filter(task::Column::Uuid.eq(*uuid))
            .one(conn)
            .await?
            .map(|t| t.remote_id)
            .ok_or_else(|| anyhow::anyhow!("Task not found: {}", uuid))
    }

    /// Get a single task by UUID.
    pub async fn get_by_id<C>(conn: &C, uuid: &Uuid) -> Result<Option<task::Model>>
    where
        C: ConnectionTrait,
    {
        Ok(task::Entity::find().filter(task::Column::Uuid.eq(*uuid)).one(conn).await?)
    }

    /// Get a single task by remote_id and backend_uuid.
    pub async fn get_by_remote_id<C>(conn: &C, backend_uuid: &Uuid, remote_id: &str) -> Result<Option<task::Model>>
    where
        C: ConnectionTrait,
    {
        Ok(task::Entity::find()
            .filter(task::Column::BackendUuid.eq(*backend_uuid))
            .filter(task::Column::RemoteId.eq(remote_id))
            .one(conn)
            .await?)
    }

    /// Get all tasks for a specific project.
    pub async fn get_for_project<C>(conn: &C, project_uuid: &Uuid) -> Result<Vec<task::Model>>
    where
        C: ConnectionTrait,
    {
        Ok(task::Entity::find()
            .filter(task::Column::ProjectUuid.eq(*project_uuid))
            .order_by_asc(task::Column::OrderIndex)
            .all(conn)
            .await?)
    }

    /// Search tasks by content or description.
    pub async fn search<C>(conn: &C, query: &str) -> Result<Vec<task::Model>>
    where
        C: ConnectionTrait,
    {
        use sea_orm::sea_query::Expr;
        Ok(task::Entity::find()
            .filter(
                Expr::col(task::Column::Content)
                    .like(format!("%{}%", query))
                    .or(Expr::col(task::Column::Description).like(format!("%{}%", query))),
            )
            .order_by_asc(task::Column::OrderIndex)
            .all(conn)
            .await?)
    }

    /// Get tasks with a specific label.
    pub async fn get_with_label<C>(conn: &C, label_uuid: Uuid) -> Result<Vec<task::Model>>
    where
        C: ConnectionTrait,
    {
        Ok(task::Entity::find()
            .filter(
                task::Column::Uuid.in_subquery(
                    task_label::Entity::find()
                        .filter(task_label::Column::LabelUuid.eq(label_uuid))
                        .select_only()
                        .column(task_label::Column::TaskUuid)
                        .into_query(),
                ),
            )
            .order_by_asc(task::Column::OrderIndex)
            .all(conn)
            .await?)
    }

    /// Get tasks for the "Today" view (overdue + today).
    pub async fn get_for_today<C>(conn: &C, today: &str) -> Result<Vec<task::Model>>
    where
        C: ConnectionTrait,
    {
        let overdue_tasks = task::Entity::overdue(today).all(conn).await?;
        let today_tasks = task::Entity::due_today(today).all(conn).await?;

        let mut result = overdue_tasks;
        result.extend(today_tasks);
        Ok(result)
    }

    /// Get tasks scheduled for tomorrow.
    pub async fn get_for_tomorrow<C>(conn: &C, tomorrow: &str) -> Result<Vec<task::Model>>
    where
        C: ConnectionTrait,
    {
        Ok(task::Entity::find()
            .filter(task::Column::DueDate.eq(tomorrow))
            .order_by_asc(task::Column::OrderIndex)
            .all(conn)
            .await?)
    }

    /// Get tasks for the "Upcoming" view (overdue + today + next 3 months).
    pub async fn get_for_upcoming<C>(conn: &C, today: &str, three_months_later: &str) -> Result<Vec<task::Model>>
    where
        C: ConnectionTrait,
    {
        let overdue_tasks = task::Entity::overdue(today).all(conn).await?;
        let today_tasks = task::Entity::due_today(today).all(conn).await?;
        let future_tasks = task::Entity::due_between(today, three_months_later).all(conn).await?;

        let mut result = overdue_tasks;
        result.extend(today_tasks);
        result.extend(future_tasks.into_iter().filter(|task| {
            if let Some(due_date) = &task.due_date {
                due_date != today
            } else {
                true
            }
        }));
        Ok(result)
    }

    /// Get tasks soft-deleted locally but not yet pushed to the backend.
    ///
    /// Deletion is deferred: `delete_task` only flips `is_deleted` locally, and the
    /// next sync is responsible for telling the backend before the snapshot drops
    /// the row for good.
    pub async fn get_pending_deletions<C>(conn: &C, backend_uuid: &Uuid) -> Result<Vec<task::Model>>
    where
        C: ConnectionTrait,
    {
        Ok(task::Entity::find()
            .filter(task::Column::BackendUuid.eq(*backend_uuid))
            .filter(task::Column::IsDeleted.eq(true))
            .all(conn)
            .await?)
    }

    /// Highest `order_index` currently cached for this backend, or `-1` if it has no tasks.
    ///
    /// Used to append a freshly created task after every existing one, since the
    /// backend no longer reports a real order (see `order_index: 0` in
    /// `backend/todoist.rs`) and the cache now derives it from snapshot position.
    pub async fn get_max_order_index<C>(conn: &C, backend_uuid: &Uuid) -> Result<i32>
    where
        C: ConnectionTrait,
    {
        Ok(task::Entity::find()
            .filter(task::Column::BackendUuid.eq(*backend_uuid))
            .order_by_desc(task::Column::OrderIndex)
            .one(conn)
            .await?
            .map(|task| task.order_index)
            .unwrap_or(-1))
    }

    /// Update a task in the database.
    pub async fn update<C>(conn: &C, task: task::ActiveModel) -> Result<task::Model>
    where
        C: ConnectionTrait,
    {
        use sea_orm::ActiveModelTrait;
        Ok(task.update(conn).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::{backend, project};
    use crate::storage::LocalStorage;
    use sea_orm::ActiveValue::Set;

    async fn test_storage(label: &str) -> (std::path::PathBuf, LocalStorage, Uuid, Uuid) {
        let db_path = std::env::temp_dir().join(format!("terminalist-task-repo-{label}-{}.db", Uuid::new_v4()));
        let storage = LocalStorage::new_at(db_path.clone()).await.unwrap();

        let backend_uuid = Uuid::new_v4();
        let project_uuid = Uuid::new_v4();

        backend::Entity::insert(backend::ActiveModel {
            uuid: Set(backend_uuid),
            backend_type: Set("test".to_string()),
            name: Set("Test".to_string()),
            credentials: Set("{}".to_string()),
        })
        .exec(&storage.conn)
        .await
        .unwrap();

        project::Entity::insert(project::ActiveModel {
            uuid: Set(project_uuid),
            backend_uuid: Set(backend_uuid),
            remote_id: Set("p1".to_string()),
            name: Set("Project".to_string()),
            is_favorite: Set(false),
            is_inbox_project: Set(false),
            order_index: Set(0),
            parent_uuid: Set(None),
            is_deleted: Set(false),
        })
        .exec(&storage.conn)
        .await
        .unwrap();

        (db_path, storage, backend_uuid, project_uuid)
    }

    async fn insert_task(
        conn: &sea_orm::DatabaseConnection,
        backend_uuid: Uuid,
        project_uuid: Uuid,
        remote_id: &str,
        order_index: i32,
        is_completed: bool,
        is_deleted: bool,
    ) -> Uuid {
        let uuid = Uuid::new_v4();
        task::Entity::insert(task::ActiveModel {
            uuid: Set(uuid),
            backend_uuid: Set(backend_uuid),
            remote_id: Set(remote_id.to_string()),
            content: Set(remote_id.to_string()),
            description: Set(None),
            project_uuid: Set(project_uuid),
            section_uuid: Set(None),
            parent_uuid: Set(None),
            priority: Set(1),
            order_index: Set(order_index),
            due_date: Set(None),
            due_datetime: Set(None),
            is_recurring: Set(false),
            deadline: Set(None),
            duration: Set(None),
            is_completed: Set(is_completed),
            is_deleted: Set(is_deleted),
        })
        .exec(conn)
        .await
        .unwrap();
        uuid
    }

    async fn teardown(db_path: std::path::PathBuf, storage: LocalStorage) {
        storage.conn.close().await.unwrap();
        let _ = std::fs::remove_file(db_path);
    }

    /// Deleting or completing a task must not move its row: neither status is a sort key
    /// any more, so `order_index` alone decides position, exactly as when every task is
    /// active.
    #[tokio::test]
    async fn get_for_project_orders_by_order_index_regardless_of_status() {
        let (db_path, storage, backend_uuid, project_uuid) = test_storage("order-ignores-status").await;

        insert_task(&storage.conn, backend_uuid, project_uuid, "first", 0, false, false).await;
        // Deleted, but earlier in order_index than "third": it must still come before it.
        insert_task(&storage.conn, backend_uuid, project_uuid, "second", 1, false, true).await;
        insert_task(&storage.conn, backend_uuid, project_uuid, "third", 2, true, false).await;

        let tasks = TaskRepository::get_for_project(&storage.conn, &project_uuid).await.unwrap();
        let remote_ids: Vec<&str> = tasks.iter().map(|t| t.remote_id.as_str()).collect();
        teardown(db_path, storage).await;

        assert_eq!(
            remote_ids,
            vec!["first", "second", "third"],
            "a deleted or completed task must keep its place in order_index order"
        );
    }

    #[tokio::test]
    async fn get_max_order_index_is_minus_one_when_empty() {
        let (db_path, storage, backend_uuid, _project_uuid) = test_storage("max-order-empty").await;

        let max = TaskRepository::get_max_order_index(&storage.conn, &backend_uuid).await.unwrap();
        teardown(db_path, storage).await;

        assert_eq!(max, -1);
    }

    #[tokio::test]
    async fn get_max_order_index_finds_the_highest_value() {
        let (db_path, storage, backend_uuid, project_uuid) = test_storage("max-order").await;

        insert_task(&storage.conn, backend_uuid, project_uuid, "a", 3, false, false).await;
        insert_task(&storage.conn, backend_uuid, project_uuid, "b", 7, false, false).await;
        insert_task(&storage.conn, backend_uuid, project_uuid, "c", 1, false, false).await;

        let max = TaskRepository::get_max_order_index(&storage.conn, &backend_uuid).await.unwrap();
        teardown(db_path, storage).await;

        assert_eq!(max, 7);
    }

    #[tokio::test]
    async fn get_pending_deletions_returns_only_deleted_tasks_for_this_backend() {
        let (db_path, storage, backend_uuid, project_uuid) = test_storage("pending-deletions").await;

        insert_task(&storage.conn, backend_uuid, project_uuid, "kept", 0, false, false).await;
        insert_task(&storage.conn, backend_uuid, project_uuid, "deleted", 1, false, true).await;

        let other_backend_uuid = Uuid::new_v4();
        backend::Entity::insert(backend::ActiveModel {
            uuid: Set(other_backend_uuid),
            backend_type: Set("test".to_string()),
            name: Set("Other".to_string()),
            credentials: Set("{}".to_string()),
        })
        .exec(&storage.conn)
        .await
        .unwrap();
        insert_task(
            &storage.conn,
            other_backend_uuid,
            project_uuid,
            "deleted-elsewhere",
            0,
            false,
            true,
        )
        .await;

        let pending = TaskRepository::get_pending_deletions(&storage.conn, &backend_uuid)
            .await
            .unwrap();
        let remote_ids: Vec<&str> = pending.iter().map(|t| t.remote_id.as_str()).collect();
        teardown(db_path, storage).await;

        assert_eq!(remote_ids, vec!["deleted"]);
    }
}
