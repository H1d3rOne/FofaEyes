# FofaEyes 技术方案文档

> FOFA 搜索 API 参数化客户端 —— 从浏览器抓包到签名算法逆向的完整实现记录

## 1. 背景与目标

### 1.1 起因

在 BurpEyes（浏览器 HTTP 抓包扩展）的实测中，捕获到一组 `fofa.info` 搜索请求。这些请求带有 RSA 签名的 `sign` 参数，直接用普通 HTTP 客户端改写查询词会失败。

### 1.2 目标

把抓包中的请求过程做成**参数可控的脚本**，能自由修改搜索词（query）、过滤条件、分页等参数，独立运行、零第三方依赖。

### 1.3 关键约束

抓包分析发现签名具有**参数绑定性**：

| 参数 | 值示例 | 是否参与签名 |
|---|---|---|
| `qbase64` | `YXBwPSJTdWIyQVBJIg==` | ✅ |
| `filter_type` | `last_year` | ✅ |
| `ts` | `1796222332173` | ✅ |
| `lang` | `zh-CN` | ✅ |
| `sign` | 344 字符 RSA 签名 | — |
| `app_id` | `9e9fb943...` | ❌（最后追加） |

因此**无法简单重放**——改 query 签名即失效。必须复现签名算法。

---

## 2. 抓包分析

### 2.1 请求概览

通过 BurpEyes 的 MCP Bridge 工具 `list_requests` / `get_request` 读取到 13 条请求：

- `GET /result?qbase64=...` — 搜索主页面（SSR）
- `GET /v1/m/profile` — 用户信息
- `GET /v1/search/tip` — 搜索提示
- `GET /v1/search/stats` — 搜索统计（数量/分布）
- `GET /v1/search/stats/fid` — 按指纹统计
- `GET /v1/search/fraud/count` — 风险计数
- `GET /v1/m/users/perm/list` — 权限列表
- 若干 `OPTIONS` 预检请求（CORS）

### 2.2 鉴权结构

```
Authorization: eyJhbGciOiJIUzUxMiIsInR5...   (JWT HS512, 232 字符)
Cookie: fofa_token=<JWT>; fofa_refresh_token=<JWT>; user=<JSON>; ...
X-Fofa-Timezone: Asia/Shanghai
```

关键发现：**`Authorization` 的值等于 Cookie 中 `fofa_token` 的值**（长度均为 232 字符）。所以只需从浏览器 Cookie 提取一个值即可同时满足两处鉴权。

### 2.3 签名特征

- 长度固定 **344 字符** → RSA-2048 签名（256 字节）base64 编码
- 相同参数（含 ts）签名完全一致 → 确定性签名，无随机Padding
- 绑定全部查询参数 → 必须逆向算法

---

## 3. 签名算法逆向

### 3.1 入口定位

从抓包主页面 HTML 提取到脚本：

```
https://v5static.fofa.info/_nuxt/C1NsB_Ym.js   (490 KB)
```

在 JS 中搜索 `sign`、`.sign(` 等关键词，定位到请求拦截器代码片段：

```javascript
const g = {...s.params||{}};
g.ts = Date.now();
g.lang === void 0 && (g.lang = _);
const v = JSON.parse(JSON.stringify(g));
v.sign = Fo(v, f) || "";
v.app_id = Do;
s.params = v;
```

同时找到 `Do`（app_id 常量）：

```javascript
Do = "9e9fb94330d97833acfbc041ee1a76793f1bc691"
```

### 3.2 签名函数 Fo

在 JS 偏移 112175 处找到函数定义：

```javascript
function Fo(e, t) {
  const r = {}, n = {};
  for (const o in e) String(e[o]) && (r[o] = e[o]);
  Object.keys(r).sort().forEach(o => { n[o] = r[o] });
  let a = "";
  Object.keys(n).forEach(o => { a += `${o}${n[o]}` });
  if (!t) return "";
  try {
    const o = vo.pki.privateKeyFromPem(t),
          i = vo.md.sha256.create();
    i.update(a, "utf8");
    const s = o.sign(i);
    return vo.util.encode64(s)
  } catch { return "" }
}
```

**算法总结**：

1. 过滤掉值为空的字段（truthy 判断）
2. 按 key 字典序排序
3. 拼接成 `key1value1key2value2...`
4. RSA-SHA256（PKCS#1 v1.5）用私钥签名
5. base64 编码输出

### 3.3 密钥来源追踪

`Fo(v, f)` 中的 `f` 来自：

```javascript
const f = L1(ft().public.apiKey || "")
```

`L1` 定义（JS 偏移 194363）：

```javascript
const I1 = "fofa-v5-secure-2025";
function L1(e) {
  if (!e) return "";
  try { return dc.AES.decrypt(e, I1).toString(dc.enc.Utf8) }
  catch { return console.error(t), "" }
}
```

而 `public.apiKey` 在页面 HTML 的 `window.__NUXT__` 中：

```javascript
window.__NUXT__.config = {
  public: {
    baseUrl: "https://api.fofa.info/v1/",
    apiKey: "U2FsdGVkX1/+C9AcbsxHGO02c1xonailPUJ+..."
  }
}
```

`U2FsdGVkX1` 是 CryptoJS 的 OpenSSL 格式标识：

```
[8 字节 "Salted__"] [8 字节 salt] [密文]
```

密钥派生使用 **EVP_BytesToKey（MD5 迭代）**：

```
D_1 = MD5(password + salt)
D_2 = MD5(D_1 + password + salt)
key = D_1[:32]   (AES-256)
iv  = D_1[32:48]
```

解密结果即 RSA 私钥 PEM（`-----BEGIN RSA PRIVATE KEY-----`，PKCS#1 格式）。

### 3.4 完整签名链路

```
页面 HTML (apiKey 密文)
    │
    ├─ AES-256-CBC 解密 (口令 "fofa-v5-secure-2025", CryptoJS OpenSSL KDF)
    ▼
RSA 私钥 PEM
    │
    ├─ 参数过滤 → 排序 → 拼接
    ▼
SHA256 → DigestInfo → PKCS#1 v1.5 Padding → RSA 私钥加密 → base64
    ▼
sign 参数
```

### 3.5 验证

用抓包中 `/v1/search/stats` 的参数复现：

```
拼接串: filter_typelast_yearlangzh-CNqbase64YXBwPSJTdWIyQVBJIg==ts1796222332173

复现 sign: e5vDqayozhup629lD/urXg6/eU6cRznr4m/fiHqJf+rOH64T0HoBL5MxtZZowCMnv5pJ9L+4JkXtk17IWUtSCG5Zx2oGguDYkDh5ckHJA13EqEnRHhD1Q8VQclA28KnC2wApUjtpt0P16YlC4Cd4/...

抓包 sign: e5vDqayozhup629lD/urXg6/eU6cRznr4m/fiHqJf+...
```

**逐字节一致**，算法确认无误。

---

## 4. 实现设计

### 4.1 技术选型

| 维度 | 选择 | 理由 |
|---|---|---|
| 语言 | Python 3 | 安全工具生态、语法简洁 |
| 依赖 | **零第三方依赖** | 纯标准库实现 RSA 签名，避免 pip 安装问题 |
| HTTP | `urllib.request` | 标准库自带 |
| 凭证 | 环境变量 | 不落盘、不硬编码 |

### 4.2 核心模块

```
fofa_client.py
├── RSA 签名模块（纯标准库）
│   ├── _pem_to_der()       PEM → DER
│   ├── _der_int()          ASN.1 INTEGER 解析
│   ├── _parse_rsa_private() 提取 n / d
│   └── Signer.sign()       PKCS#1 v1.5 签名
│
├── FofaClient 客户端
│   ├── request()           通用签名请求
│   ├── stats()             搜索统计
│   ├── tip()               搜索提示
│   ├── fraud_count()       风险计数
│   ├── profile()           用户信息
│   └── permissions()       权限列表
│
└── CLI 入口
    └── argparse 子命令 + --query / --filter-type / --param
```

### 4.3 RSA 签名纯标准库实现

Python 标准库没有 RSA 签名能力，需手工实现 PKCS#1 v1.5：

```python
# 1. 解析 PKCS#1 私钥 DER → n, e, d
# 2. SHA256 digest + DER DigestInfo 前缀
t = bytes.fromhex("3031300d060960864801650304020105000420") + hashlib.sha256(msg).digest()
# 3. EMSA-PKCS1-v1_5 padding: 00 01 FF...FF 00 + t
em = b"\x00\x01" + b"\xff" * (k - len(t) - 3) + b"\x00" + t
# 4. 模幂运算
s = pow(int.from_bytes(em, "big"), d, n)
# 5. 定长输出 + base64
base64.b64encode(s.to_bytes(k, "big"))
```

**为何不用 CRT**：2048 位模幂在 Python 中约 10ms，单次请求完全够用，简化实现。

### 4.4 参数可控设计

- `--query`：FOFA 搜索语法，自动 base64 编码为 `qbase64`
- `--filter-type`：时间过滤（last_year / 3y / all）
- `--param key=value`：raw 模式任意参数，可重复
- `raw` 子命令：任意端点 + 任意参数，最大灵活度

`ts` 自动生成（毫秒时间戳），`lang` 可覆盖，`app_id` 自动追加。

---

## 5. 验证结果

### 5.1 签名一致性

| 测试 | 结果 |
|---|---|
| 抓包参数复现 sign | ✅ 344 字符逐字节一致 |
| Python 版 vs Node 版 | ✅ 输出相同 |
| 换参数后签名变化 | ✅ 符合预期 |

### 5.2 真实 API 调用

| 端点 | 参数 | 结果 |
|---|---|---|
| `stats` | `app="Sub2API"` | code:0, size=164,934, ips=95,850 |
| `stats` | `app="nginx"` | code:0, size=1,173,623,036, ips=82,871,729 |
| `profile` | — | code:0 |
| `tip` | `app="nginx"` | code:0 |

换搜索词返回不同统计值，证明签名与参数传递均正确。

---

## 6. 安全与合规

### 6.1 凭证处理

- 脚本**不含任何真实 token**，`FOFA_TOKEN` / `FOFA_COOKIE` 从环境变量读取
- 测试用的临时凭证文件已清理
- 建议凭证放 `.env` 并加入 `.gitignore`

### 6.2 签名密钥性质

`signing_key.pem` 是从 **fofa.info 公开前端代码**中解密得到的公开密钥（前端必须下发它才能让浏览器端签名）。它用于理解和复现公开接口协议，不涉及任何用户私有凭证。

### 6.3 风险提示

- FOFA 官方可能变更签名算法或前端密钥，届时脚本需同步更新
- 请求频率请遵守 FOFA 服务条款，避免触发风控
- 抓取的数据可能包含敏感信息，注意脱敏

---

## 7. 已知限制

| 限制 | 说明 |
|---|---|
| 搜索结果列表端点未覆盖 | 抓包中只出现统计类端点，`/v1/search/all` 等需在前端进一步定位 |
| 无重试/限流 | 当前为简单实现，高频调用需自行加退避 |
| 签名密钥硬编码 | 官方更新密钥后需手动替换 `signing_key.pem` |

## 8. 附录：关键常量

| 常量 | 值 |
|---|---|
| APP_ID | `9e9fb94330d97833acfbc041ee1a76793f1bc691` |
| AES 口令 | `fofa-v5-secure-2025` |
| 默认 API | `https://api.fofa.info/v1/` |
| 默认语言 | `zh-CN` |
| 签名算法 | RSA-SHA256 / PKCS#1 v1.5 / base64 |
| 前端 JS | `https://v5static.fofa.info/_nuxt/C1NsB_Ym.js` |
