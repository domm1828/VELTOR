//! Task management: tracking commands and jobs in progress (plan §6, §10).
//!
//! VELTOR runs independent tasks per terminal, SSH session and agent (plan
//! §"Tareas independientes…"). This is the pure registry that the task view
//! renders: each task has an id, a kind, a label and a status. Starting and
//! driving the real work lives elsewhere; this tracks what is in flight.

/// What kind of work a task represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskKind {
    /// A local command / job.
    Command,
    /// Work tied to an SSH session.
    Ssh,
    /// An AI agent run.
    Agent,
    /// A Docker operation.
    Docker,
    Other,
}

/// A task's lifecycle status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskStatus {
    Running,
    Succeeded,
    /// Finished unsuccessfully; carries an exit code when known.
    Failed(Option<i32>),
    Cancelled,
}

impl TaskStatus {
    pub fn is_finished(&self) -> bool {
        !matches!(self, TaskStatus::Running)
    }

    pub fn label(&self) -> &'static str {
        match self {
            TaskStatus::Running => "running",
            TaskStatus::Succeeded => "succeeded",
            TaskStatus::Failed(_) => "failed",
            TaskStatus::Cancelled => "cancelled",
        }
    }
}

/// A tracked task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: u64,
    pub kind: TaskKind,
    pub label: String,
    pub status: TaskStatus,
}

/// The table of in-flight (and recently finished) tasks.
#[derive(Debug, Default)]
pub struct TaskTable {
    next_id: u64,
    tasks: Vec<Task>,
}

impl TaskTable {
    pub fn new() -> TaskTable {
        TaskTable::default()
    }

    /// Start tracking a task (status `Running`); returns its id.
    pub fn start(&mut self, kind: TaskKind, label: impl Into<String>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.tasks.push(Task {
            id,
            kind,
            label: label.into(),
            status: TaskStatus::Running,
        });
        id
    }

    pub fn list(&self) -> &[Task] {
        &self.tasks
    }

    pub fn get(&self, id: u64) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    fn task_mut(&mut self, id: u64) -> Option<&mut Task> {
        self.tasks.iter_mut().find(|t| t.id == id)
    }

    /// Set a task's status, but never move it out of a finished state. Returns
    /// whether it changed.
    pub fn set_status(&mut self, id: u64, status: TaskStatus) -> bool {
        match self.task_mut(id) {
            Some(t) if !t.status.is_finished() => {
                t.status = status;
                true
            }
            _ => false,
        }
    }

    /// Mark a task finished by success, carrying an exit code on failure.
    pub fn finish(&mut self, id: u64, code: i32) -> bool {
        let status = if code == 0 {
            TaskStatus::Succeeded
        } else {
            TaskStatus::Failed(Some(code))
        };
        self.set_status(id, status)
    }

    /// Cancel a running task.
    pub fn cancel(&mut self, id: u64) -> bool {
        self.set_status(id, TaskStatus::Cancelled)
    }

    /// Tasks that are still running.
    pub fn running(&self) -> impl Iterator<Item = &Task> {
        self.tasks.iter().filter(|t| !t.status.is_finished())
    }

    pub fn running_count(&self) -> usize {
        self.running().count()
    }

    /// Drop finished tasks from the table.
    pub fn prune_finished(&mut self) {
        self.tasks.retain(|t| !t.status.is_finished());
    }

    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_assigns_ids_and_running_status() {
        let mut table = TaskTable::new();
        let a = table.start(TaskKind::Command, "cargo build");
        let b = table.start(TaskKind::Agent, "claude");
        assert_eq!((a, b), (0, 1));
        assert_eq!(table.get(a).unwrap().status, TaskStatus::Running);
        assert_eq!(table.running_count(), 2);
    }

    #[test]
    fn finish_maps_exit_code_to_status() {
        let mut table = TaskTable::new();
        let ok = table.start(TaskKind::Command, "a");
        let bad = table.start(TaskKind::Command, "b");
        assert!(table.finish(ok, 0));
        assert!(table.finish(bad, 2));
        assert_eq!(table.get(ok).unwrap().status, TaskStatus::Succeeded);
        assert_eq!(table.get(bad).unwrap().status, TaskStatus::Failed(Some(2)));
        assert_eq!(table.running_count(), 0);
    }

    #[test]
    fn finished_tasks_do_not_transition() {
        let mut table = TaskTable::new();
        let id = table.start(TaskKind::Ssh, "remote");
        assert!(table.finish(id, 0));
        // Cannot cancel or re-finish a completed task.
        assert!(!table.cancel(id));
        assert!(!table.finish(id, 1));
        assert_eq!(table.get(id).unwrap().status, TaskStatus::Succeeded);
    }

    #[test]
    fn cancel_and_prune() {
        let mut table = TaskTable::new();
        let a = table.start(TaskKind::Docker, "build image");
        let _b = table.start(TaskKind::Command, "sleep");
        assert!(table.cancel(a));
        assert_eq!(table.get(a).unwrap().status, TaskStatus::Cancelled);
        table.prune_finished();
        assert_eq!(table.list().len(), 1);
    }

    #[test]
    fn unknown_id_is_false() {
        let mut table = TaskTable::new();
        assert!(!table.finish(42, 0));
        assert!(table.get(42).is_none());
    }
}
