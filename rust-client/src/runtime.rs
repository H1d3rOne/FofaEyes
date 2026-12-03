//! 共享 tokio 运行时。
//!
//! wreq 是异步客户端，但本项目的调用方（CLI 主流程、Tauri 的 `spawn_blocking`、
//! MCP 的 std 线程）都是同步上下文，因此统一在这里做「共享 runtime + block_on」。
//!
//! 注意：不在 async 上下文里直接 `block_on`，否则会 panic
//! （`Cannot start a runtime from within a runtime`）。
//! 检测到当前线程已处于 runtime 时，自动转到独立 std 线程执行。

use std::future::Future;
use std::sync::LazyLock;
use tokio::runtime::{Handle, Runtime};

static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("fofa-io")
        .build()
        .expect("初始化 tokio 运行时失败")
});

/// 在共享运行时上同步执行 future。
pub fn block_on<F>(future: F) -> F::Output
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    if Handle::try_current().is_ok() {
        // 已在 runtime 内（例如 Tauri 直接 await 本函数），换独立线程执行。
        std::thread::spawn(move || RUNTIME.block_on(future))
            .join()
            .unwrap_or_else(|_| panic!("IO 线程异常退出"))
    } else {
        RUNTIME.block_on(future)
    }
}
