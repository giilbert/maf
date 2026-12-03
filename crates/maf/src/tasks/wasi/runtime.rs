use std::cell::{Ref, RefCell, RefMut};
use std::collections::VecDeque;
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::task::{Context, Poll, Waker};

use wasi::io::poll::Pollable;

use super::gen_vec::GenVec;
use super::task::{Task, TaskHandle, TaskId};
use super::waker;

thread_local! {
    /// The runtime used by [`Runtime::current`]. WASI guests are single-threaded, so a thread-local
    /// is equivalent to a global here without needing an `unsafe impl Sync`.
    static GLOBAL_RUNTIME: RefCell<Option<Runtime>> = const { RefCell::new(None) };
}

#[derive(Debug, Clone)]
pub struct Runtime {
    inner: Rc<RefCell<RuntimeInner>>,
}

/// A pollable registered with the runtime, along with the waker to call once it is ready.
///
/// The pollable itself is owned by the future waiting on it; the runtime only holds a weak
/// reference, so a future dropped before its pollable fires (e.g. the losing branch of a
/// `select!`) is unregistered automatically.
#[derive(Debug)]
struct RegisteredPollable {
    pollable: Weak<Pollable>,
    waker: Waker,
    name: Option<&'static str>,
}

#[derive(Debug)]
pub struct RuntimeInner {
    tasks: GenVec<TaskHandle>,
    /// Tasks that are ready to be polled: newly spawned tasks and tasks whose waker was called.
    ready_tasks: VecDeque<TaskId>,
    pollables: Vec<RegisteredPollable>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

impl Runtime {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(RuntimeInner {
                tasks: GenVec::new(),
                ready_tasks: VecDeque::new(),
                pollables: Vec::new(),
            })),
        }
    }

    pub(crate) fn inner(&self) -> Ref<'_, RuntimeInner> {
        self.inner.borrow()
    }

    pub(crate) fn inner_mut(&self) -> RefMut<'_, RuntimeInner> {
        self.inner.borrow_mut()
    }

    /// Marks a task as ready to be polled. Used by wakers.
    ///
    /// This only enqueues the task; [`Self::blocking_poll`] does the polling. Polling directly
    /// from inside a waker would re-enter a task that is already being polled whenever it wakes
    /// itself (yielding, `select!`, releasing a lock it also waits on), which panics on the
    /// task's `RefCell`.
    pub(super) fn schedule(&self, task_id: TaskId) {
        self.inner_mut().ready_tasks.push_back(task_id);
    }

    /// Polls a task once. Does nothing if the task has already finished (a stale wake-up).
    fn poll_task(&self, task_id: TaskId) {
        let Some(task) = self.inner().tasks.get(task_id).cloned() else {
            return;
        };

        let waker = waker::create_waker(self.clone(), task_id);
        let mut ctx = Context::from_waker(&waker);

        // Wakers only enqueue, so a task is never polled while it is already being polled.
        let is_ready = task.inner_mut().future.as_mut().poll(&mut ctx).is_ready();
        if is_ready {
            let removed = self.inner_mut().tasks.remove(task_id);
            // `task` still holds the future, so it is dropped (possibly waking other tasks) only
            // when this function returns, outside of any runtime borrow.
            drop(removed);
        }
    }

    /// Drives every task until none are ready and no pollables remain.
    pub fn blocking_poll(&self) {
        loop {
            // Run every ready task. Tasks woken while doing so are queued and picked up here too.
            loop {
                let next = self.inner_mut().ready_tasks.pop_front();
                match next {
                    Some(task_id) => self.poll_task(task_id),
                    None => break,
                }
            }

            // Drop registrations whose future has gone away, and keep the rest alive while we
            // wait on them.
            let live: Vec<(Rc<Pollable>, RegisteredPollable)> = self
                .inner_mut()
                .pollables
                .drain(..)
                .filter_map(|registered| Some((registered.pollable.upgrade()?, registered)))
                .collect();

            if live.is_empty() {
                break;
            }

            let pollable_refs = live.iter().map(|(p, _)| p.as_ref()).collect::<Vec<_>>();
            let ready_indices = wasi::io::poll::poll(&pollable_refs);
            drop(pollable_refs);

            // Wake the futures whose pollables are ready; re-register the rest. A woken future
            // that is still not ready simply registers again when it is polled.
            let mut ready = vec![false; live.len()];
            for index in ready_indices {
                ready[index as usize] = true;
            }

            let mut to_wake = Vec::new();
            {
                let mut inner = self.inner_mut();
                for ((_pollable, registered), is_ready) in live.into_iter().zip(ready) {
                    if is_ready {
                        to_wake.push(registered.waker);
                    } else {
                        inner.pollables.push(registered);
                    }
                }
            }

            // Wake outside the borrow: waking schedules onto `ready_tasks`.
            for waker in to_wake {
                waker.wake();
            }
        }
    }

    fn add_pollable(&self, pollable: &Rc<Pollable>, waker: Waker, name: Option<&'static str>) {
        let mut inner = self.inner_mut();

        // A future is re-polled on every wake-up, and registers again each time it is pending.
        // `poll_task` creates a fresh waker for every poll, so match on the pollable alone and
        // keep only the latest waker (a pollable is owned by a single future, so one task).
        let weak = Rc::downgrade(pollable);
        if let Some(registered) = inner
            .pollables
            .iter_mut()
            .find(|registered| registered.pollable.ptr_eq(&weak))
        {
            if !registered.waker.will_wake(&waker) {
                registered.waker = waker;
            }
            return;
        }

        inner.pollables.push(RegisteredPollable {
            pollable: weak,
            waker,
            name,
        });
    }

    pub fn spawn<F: IntoFuture + 'static>(&self, fut: F) -> JoinHandle<F::Output>
    where
        F::Output: 'static,
    {
        let state = Rc::new(RefCell::new(JoinState::<F::Output>::default()));

        let task_state = Rc::clone(&state);
        let future = Box::pin(async move {
            let output = fut.into_future().await;
            JoinState::complete(&task_state, output);
        });

        let id = self
            .inner_mut()
            .tasks
            .push(TaskHandle::new(Task { future }));
        self.schedule(id);

        JoinHandle { state }
    }

    /// Returns the runtime set with [`Self::global`].
    ///
    /// # Panics
    ///
    /// Panics if no runtime has been set, which is a bug in the app's entry point (the `maf::run!`
    /// export sets one up before running any user code).
    pub fn current() -> Runtime {
        GLOBAL_RUNTIME.with_borrow(|runtime| runtime.clone().expect("no global runtime set"))
    }

    /// Registers `pollable` with the current runtime: the task polled with `cx` is woken once the
    /// pollable is ready. The caller keeps ownership of the pollable and must keep it alive for as
    /// long as it wants to be woken.
    pub fn new_waker(cx: &Context, pollable: &Rc<Pollable>, name: Option<&'static str>) {
        Self::current().add_pollable(pollable, cx.waker().clone(), name);
    }

    /// Sets this runtime as the one returned by [`Self::current`].
    pub fn global(self) {
        GLOBAL_RUNTIME.with_borrow_mut(|runtime| *runtime = Some(self));
    }

    #[allow(dead_code)]
    pub(crate) fn debug_pollables(&self) {
        let inner = self.inner();

        let header = format!("----- {} pollables -----", inner.pollables.len());
        println!("{header}");
        for (index, registered) in inner.pollables.iter().enumerate() {
            println!(
                "[{index}] `{}` alive={}",
                registered.name.unwrap_or("<unnamed>"),
                registered.pollable.strong_count() > 0
            );
        }
        println!("{}", "-".repeat(header.len()));
    }
}

/// Shared state between a spawned task and its [`JoinHandle`].
struct JoinState<T> {
    output: Option<T>,
    /// Waker of a [`JoinHandleFuture`] waiting for the output.
    waker: Option<Waker>,
    /// Callback registered with [`JoinHandle::on_finish`].
    on_finish: Option<Box<dyn FnOnce(T)>>,
}

impl<T> Default for JoinState<T> {
    fn default() -> Self {
        Self {
            output: None,
            waker: None,
            on_finish: None,
        }
    }
}

impl<T> JoinState<T> {
    /// Delivers a finished task's output to whoever is waiting for it.
    fn complete(state: &RefCell<Self>, output: T) {
        // Take what we need and release the borrow before running user callbacks or wakers.
        let on_finish = state.borrow_mut().on_finish.take();
        match on_finish {
            Some(on_finish) => on_finish(output),
            None => {
                let waker = {
                    let mut state = state.borrow_mut();
                    state.output = Some(output);
                    state.waker.take()
                };
                if let Some(waker) = waker {
                    waker.wake();
                }
            }
        }
    }
}

/// A handle to a spawned task. Dropping it detaches the task, which keeps running (like
/// `tokio::task::JoinHandle`).
pub struct JoinHandle<T> {
    state: Rc<RefCell<JoinState<T>>>,
}

impl<T> std::fmt::Debug for JoinHandle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinHandle").finish_non_exhaustive()
    }
}

impl<T: 'static> JoinHandle<T> {
    /// Calls `f` with the task's output once it finishes (immediately, if it already has).
    pub fn on_finish(self, f: impl FnOnce(T) + 'static) {
        let output = self.state.borrow_mut().output.take();
        match output {
            Some(output) => f(output),
            None => self.state.borrow_mut().on_finish = Some(Box::new(f)),
        }
    }
}

impl<T: 'static> IntoFuture for JoinHandle<T> {
    type IntoFuture = JoinHandleFuture<T>;
    type Output = T;

    fn into_future(self) -> Self::IntoFuture {
        JoinHandleFuture { state: self.state }
    }
}

#[must_use = "futures do nothing unless polled"]
pub struct JoinHandleFuture<T> {
    state: Rc<RefCell<JoinState<T>>>,
}

impl<T> std::fmt::Debug for JoinHandleFuture<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinHandleFuture").finish_non_exhaustive()
    }
}

impl<T: 'static> Future for JoinHandleFuture<T> {
    type Output = T;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.state.borrow_mut();
        match state.output.take() {
            Some(output) => Poll::Ready(output),
            None => {
                state.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}
