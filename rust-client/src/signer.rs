//! RSA-SHA256 签名（PKCS#1 v1.5），复刻 fofa.info 前端算法。
//!
//! 算法：过滤空值参数 → 按 key 字典序排序 → 拼接 key1value1key2value2...
//!       → SHA256 DigestInfo → PKCS#1 v1.5 padding → RSA 私钥加密 → base64

use base64::Engine;
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::RsaPrivateKey;
use sha2::Sha256;
use signature::{SignatureEncoding, Signer as SignerTrait};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

#[derive(Clone)]
pub struct Signer {
    signing_key: Arc<SigningKey<Sha256>>,
}

impl Signer {
    /// 从 PKCS#1 PEM 私钥文件加载签名器
    pub fn from_pem(path: &Path) -> Result<Self, String> {
        let pem = std::fs::read_to_string(path)
            .map_err(|e| format!("读取密钥文件 {} 失败: {}", path.display(), e))?;
        Self::from_pem_str(&pem)
    }

    /// 从 PEM 字符串加载签名器（供 GUI 使用内置密钥）
    pub fn from_pem_str(pem: &str) -> Result<Self, String> {
        let private = RsaPrivateKey::from_pkcs1_pem(pem)
            .map_err(|e| format!("解析 RSA 私钥失败: {}", e))?;
        Ok(Self {
            signing_key: Arc::new(SigningKey::<Sha256>::new(private)),
        })
    }

    /// 对参数签名。params 应包含所有参与签名的参数（不含 sign / app_id）。
    pub fn sign(&self, params: &BTreeMap<String, String>) -> String {
        let mut joined = String::new();
        for (key, value) in params {
            // 前端用 String(e[o]) 做 truthy 判断，空字符串被过滤
            if !value.is_empty() {
                joined.push_str(key);
                joined.push_str(value);
            }
        }
        let signature = SignerTrait::sign(&*self.signing_key, joined.as_bytes());
        base64::engine::general_purpose::STANDARD.encode(signature.to_bytes())
    }
}
