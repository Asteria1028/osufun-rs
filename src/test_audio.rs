//! 普通单元和 GPUI 测试不能占用玩家的音频设备。只有专门的设备集成测试
//! 才显式申请静音输出。按调用线程隔离，避免并行运行时影响其他用例。
use std::{cell::Cell, marker::PhantomData, rc::Rc};

thread_local! {
    static ALLOWED: Cell<bool> = const {Cell::new(false)};
    static PREVIEW_REQUESTS: Cell<u64> = const {Cell::new(0)};
}

pub fn allowed() -> bool {
    ALLOWED.get()
}

pub fn request_preview_device() -> bool {
    PREVIEW_REQUESTS.set(PREVIEW_REQUESTS.get() + 1);
    allowed()
}

pub fn preview_requests() -> u64 {
    PREVIEW_REQUESTS.get()
}

#[must_use]
pub struct MutedDevice(bool, PhantomData<Rc<()>>);

impl Drop for MutedDevice {
    fn drop(&mut self) {
        ALLOWED.set(self.0);
    }
}

pub fn muted_device() -> MutedDevice {
    MutedDevice(ALLOWED.replace(true), PhantomData)
}

#[test]
fn enabling_a_device_test_is_local_and_scoped() {
    assert!(!allowed());
    {
        let _guard = muted_device();
        assert!(allowed());
        assert!(!std::thread::spawn(allowed).join().unwrap());
        drop(muted_device());
        assert!(allowed());
    }
    assert!(!allowed());
}
