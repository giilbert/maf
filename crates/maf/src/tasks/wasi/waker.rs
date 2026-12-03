//! A [`Waker`] that schedules a task on the single-threaded WASI [`Runtime`].
//!
//! The waker's data pointer is an `Rc<WakerData>` turned into a raw pointer with
//! [`Rc::into_raw`]. Each live `RawWaker` owns exactly one strong count; the vtable functions below
//! keep that invariant:
//!
//! | function        | owns the count it is given? | net change |
//! |-----------------|-----------------------------|------------|
//! | `clone`         | no (borrowed)               | +1         |
//! | `wake`          | yes (consumed)              | -1         |
//! | `wake_by_ref`   | no (borrowed)               | 0          |
//! | `drop`          | yes (consumed)              | -1         |
//!
//! Using `Rc` (not `Arc`) breaks `Waker`'s `Send + Sync` contract, which is only sound because WASI
//! guests run on a single thread and these wakers never leave it.

use std::mem::ManuallyDrop;
use std::rc::Rc;
use std::task::{RawWaker, RawWakerVTable, Waker};

use super::Runtime;
use super::task::TaskId;

struct WakerData {
    runtime: Runtime,
    task_id: TaskId,
}

impl WakerData {
    fn wake(&self) {
        self.runtime.schedule(self.task_id);
    }
}

static VTABLE: RawWakerVTable = RawWakerVTable::new(
    clone_callback,
    wake_callback,
    wake_by_ref_callback,
    drop_callback,
);

pub(super) fn create_waker(runtime: Runtime, task_id: TaskId) -> Waker {
    let data = Rc::new(WakerData { runtime, task_id });
    let raw = RawWaker::new(Rc::into_raw(data).cast(), &VTABLE);
    // SAFETY: `raw` owns one strong count of an `Rc<WakerData>` and uses `VTABLE`, whose functions
    // uphold the `RawWakerVTable` contract as described in the module docs. The waker stays on the
    // single WASI thread.
    unsafe { Waker::from_raw(raw) }
}

/// Borrows the `WakerData` behind `ptr` without touching its reference count.
///
/// # Safety
///
/// `ptr` must come from `Rc::<WakerData>::into_raw` and that count must still be alive.
unsafe fn borrow_data(ptr: *const ()) -> ManuallyDrop<Rc<WakerData>> {
    // SAFETY: guaranteed by the caller. `ManuallyDrop` stops the count from being released.
    ManuallyDrop::new(unsafe { Rc::from_raw(ptr.cast::<WakerData>()) })
}

unsafe fn clone_callback(ptr: *const ()) -> RawWaker {
    // SAFETY: `ptr` is the data pointer of a live waker created by `create_waker`.
    let data = unsafe { borrow_data(ptr) };
    let clone = Rc::clone(&data);
    RawWaker::new(Rc::into_raw(clone).cast(), &VTABLE)
}

unsafe fn wake_callback(ptr: *const ()) {
    // SAFETY: `ptr` comes from `create_waker`/`clone_callback`, and `wake` hands us ownership of
    // its count, so it is released when `data` is dropped at the end of this function.
    let data = unsafe { Rc::from_raw(ptr.cast::<WakerData>()) };
    data.wake();
}

unsafe fn wake_by_ref_callback(ptr: *const ()) {
    // SAFETY: `ptr` is the data pointer of a live waker created by `create_waker`.
    let data = unsafe { borrow_data(ptr) };
    data.wake();
}

unsafe fn drop_callback(ptr: *const ()) {
    // SAFETY: `ptr` comes from `create_waker`/`clone_callback` and `drop` hands us ownership of
    // its count.
    drop(unsafe { Rc::from_raw(ptr.cast::<WakerData>()) });
}
