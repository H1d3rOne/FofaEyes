//! FofaEyes 共享核心库
//!
//! CLI 与 GUI（Tauri）共用同一套签名、HTTP 客户端、浏览器指纹与凭证存储逻辑。
//! 表现层（参数解析、表格渲染、交互循环）仍留在二进制 crate 的 main.rs 中。

pub mod client;
pub mod config;
pub mod fingerprint;
pub mod runtime;
pub mod router;
pub mod signer;
pub mod splitter;

/// 随仓库分发的签名密钥，来自 fofa.info 前端，不含任何用户凭证。
/// GUI 打包后无需依赖项目目录中的 signing_key.pem 路径。
pub const DEFAULT_SIGNING_KEY_PEM: &str = include_str!("../../signing_key.pem");

/// 使用内置密钥创建签名器
pub fn default_signer() -> Result<signer::Signer, String> {
    signer::Signer::from_pem_str(DEFAULT_SIGNING_KEY_PEM)
}
