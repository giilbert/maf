use std::cell::{Ref, RefCell, RefMut};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};

use super::gen_vec::GenIdx;

/// A spawned task's future. Its output is delivered through the task's join state (see
/// [`super::runtime::JoinHandle`]), so the runtime itself only drives it to completion.
pub type BoxedFuture = Pin<Box<dyn Future<Output = ()>>>;
pub type TaskId = GenIdx;

/// A unit of work that can be scheduled and executed by the runtime.
///
/// In WASI-specific code, futures that require IO are scheduled by handing off
/// [WASI I/O](https://github.com/WebAssembly/wasi-io) pollables to the runtime. The runtime relies
/// on the WASI I/O poller (the `poll(pollables[])` function) to idle and wake up the program when
/// tasks are ready to continue execution. The mechanism to do this is [`super::Runtime::new_waker()`]
///
/// This structure is meant to be used internally to keep track of the task's state (`future`).
pub struct Task {
    pub(super) future: BoxedFuture,
}

/// An owning handle to a [`Task`].
#[derive(Debug, Clone)]
pub struct TaskHandle {
    inner: Rc<RefCell<Task>>,
}

/// A weak handle to a [`Task`]. This will not keep the task alive, and will return `None` if the
/// task has been dropped.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct WeakTaskHandle {
    inner: Weak<RefCell<Task>>,
}

impl fmt::Debug for Task {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Task").finish_non_exhaustive()
    }
}

impl TaskHandle {
    pub fn new(task: Task) -> Self {
        let inner = Rc::new(RefCell::new(task));
        TaskHandle { inner }
    }

    #[allow(unused)]
    pub fn inner(&self) -> Ref<'_, Task> {
        self.inner.borrow()
    }

    pub fn inner_mut(&self) -> RefMut<'_, Task> {
        self.inner.borrow_mut()
    }

    #[allow(dead_code)]
    pub fn downgrade(&self) -> WeakTaskHandle {
        WeakTaskHandle {
            inner: Rc::downgrade(&self.inner),
        }
    }
}

impl WeakTaskHandle {
    #[allow(dead_code)]
    pub fn upgrade(&self) -> Option<TaskHandle> {
        self.inner.upgrade().map(|inner| TaskHandle { inner })
    }
}
