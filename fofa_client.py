#!/usr/bin/env python3
"""
FOFA 搜索 API 客户端（参数可控）

签名算法来自 fofa.info 前端公开代码（v5）:
  1. 过滤掉值为空的参数
  2. 按参数名排序
  3. 拼接成 "key1value1key2value2..."
  4. 用 RSA 私钥做 SHA256 签名（PKCS#1 v1.5），base64 输出

用法:
  export FOFA_TOKEN='<你的 fofa_token 或 authorization JWT>'
  export FOFA_COOKIE='<浏览器 Cookie 字符串，可选>'
  python3 fofa_client.py stats --query 'app="Sub2API"'
  python3 fofa_client.py stats --query 'app="Sub2API"' --filter-type last_year
  python3 fofa_client.py tip --query 'app="nginx"'
  python3 fofa_client.py profile
  python3 fofa_client.py raw --path /v1/search/stats --param qbase64=... --param ts=...
"""

import argparse
import base64
import hashlib
import json
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

# ============ 常量（来自 fofa.info 公开前端配置）============
APP_ID = "9e9fb94330d97833acfbc041ee1a76793f1bc691"
DEFAULT_BASE = "https://api.fofa.info/v1/"
DEFAULT_LANG = "zh-CN"
SIGN_KEY_PATH = Path(__file__).with_name("signing_key.pem")

# SHA-256 的 DER DigestInfo 前缀
SHA256_DIGESTINFO = bytes.fromhex("3031300d060960864801650304020105000420")


# ============ RSA 签名（纯标准库实现，零依赖）============
def _pem_to_der(pem: str) -> bytes:
    body = "".join(line for line in pem.strip().splitlines() if not line.startswith("-----"))
    return base64.b64decode(body)


def _der_int(data: bytes, pos: int):
    if data[pos] != 0x02:
        raise ValueError(f"expected INTEGER at {pos}, got {data[pos]:02x}")
    pos += 1
    length = data[pos]
    pos += 1
    if length & 0x80:
        nbytes = length & 0x7F
        length = int.from_bytes(data[pos:pos + nbytes], "big")
        pos += nbytes
    return int.from_bytes(data[pos:pos + length], "big"), pos + length


def _parse_rsa_private(der: bytes):
    if der[0] != 0x30:
        raise ValueError("expected SEQUENCE")
    pos = 1
    length = der[pos]
    pos += 1
    if length & 0x80:
        nbytes = length & 0x7F
        length = int.from_bytes(der[pos:pos + nbytes], "big")
        pos += nbytes
    _version, pos = _der_int(der, pos)
    n, pos = _der_int(der, pos)
    e, pos = _der_int(der, pos)
    d, pos = _der_int(der, pos)
    return n, e, d


class Signer:
    def __init__(self, key_path: Path = SIGN_KEY_PATH):
        pem = key_path.read_text(encoding="utf-8")
        self.n, self.e, self.d = _parse_rsa_private(_pem_to_der(pem))
        self.k = (self.n.bit_length() + 7) // 8

    def sign(self, params: dict) -> str:
        # 过滤空值 + 排序 + 拼接
        filtered = {k: v for k, v in params.items() if str(v)}
        joined = "".join(f"{key}{filtered[key]}" for key in sorted(filtered))
        digest = hashlib.sha256(joined.encode("utf-8")).digest()
        t = SHA256_DIGESTINFO + digest
        ps_len = self.k - len(t) - 3
        if ps_len < 8:
            raise ValueError("message too long for RSA signature")
        em = b"\x00\x01" + b"\xff" * ps_len + b"\x00" + t
        s = pow(int.from_bytes(em, "big"), self.d, self.n)
        return base64.b64encode(s.to_bytes(self.k, "big")).decode()


# ============ 客户端 ============
class FofaClient:
    def __init__(
        self,
        token: str = None,
        cookie: str = None,
        base: str = None,
        lang: str = DEFAULT_LANG,
        signer: Signer = None,
    ):
        self.token = token or os.environ.get("FOFA_TOKEN", "")
        self.cookie = cookie or os.environ.get("FOFA_COOKIE", "")
        self.base = (base or os.environ.get("FOFA_BASE", DEFAULT_BASE)).rstrip("/") + "/"
        self.lang = lang
        self.signer = signer or Signer()

    def _query_base64(self, query: str) -> str:
        return base64.b64encode(query.encode("utf-8")).decode()

    def request(self, path: str, params: dict = None, method: str = "GET") -> dict:
        """发起带签名的 API 请求。path 如 /v1/search/stats 或 search/stats。"""
        params = dict(params or {})
        # 统一 ts / lang
        params.setdefault("ts", str(int(time.time() * 1000)))
        params.setdefault("lang", self.lang)
        # 签名（注意 app_id 不参与签名，最后加）
        params["sign"] = self.signer.sign(params)
        params["app_id"] = APP_ID

        path = path.lstrip("/")
        if path.startswith("v1/"):
            path = path[3:]
        url = self.base + path + "?" + urllib.parse.urlencode(params)

        headers = {
            "Accept": "application/json, text/plain, */*",
            "Accept-Language": "zh-CN,zh;q=0.9",
            "User-Agent": (
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) "
                "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
            ),
            "X-Fofa-Timezone": "Asia/Shanghai",
        }
        if self.token:
            headers["Authorization"] = self.token
        if self.cookie:
            headers["Cookie"] = self.cookie

        req = urllib.request.Request(url, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                body = resp.read().decode("utf-8", errors="replace")
        except urllib.error.HTTPError as ex:
            body = ex.read().decode("utf-8", errors="replace")
            raise RuntimeError(f"HTTP {ex.code}: {body[:500]}") from ex
        try:
            return json.loads(body)
        except json.JSONDecodeError:
            return {"_raw": body[:2000]}

    # ---- 常用端点封装 ----
    def stats(self, query: str, filter_type: str = None, **extra) -> dict:
        """搜索统计：数量、分布等。"""
        p = {"qbase64": self._query_base64(query)}
        if filter_type:
            p["filter_type"] = filter_type
        p.update(extra)
        return self.request("search/stats", p)

    def tip(self, query: str, **extra) -> dict:
        """搜索提示。"""
        p = {"q": query}
        p.update(extra)
        return self.request("search/tip", p)

    def fraud_count(self, query: str, filter_type: str = None, **extra) -> dict:
        """欺诈/风险计数。"""
        p = {"qbase64": self._query_base64(query), "full": "false"}
        if filter_type:
            p["filter_type"] = filter_type
        p.update(extra)
        return self.request("search/fraud/count", p)

    def profile(self) -> dict:
        """当前用户信息。"""
        return self.request("m/profile")

    def permissions(self) -> dict:
        """权限列表。"""
        return self.request("m/users/perm/list")


# ============ CLI ============
def main():
    parser = argparse.ArgumentParser(description="FOFA 搜索 API 客户端（参数可控）")
    parser.add_argument("action", choices=["stats", "tip", "fraud", "profile", "perm", "raw"],
                        help="要调用的接口")
    parser.add_argument("--query", "-q", help="FOFA 搜索语法，如 app=\"nginx\"")
    parser.add_argument("--filter-type", help="过滤类型，如 last_year")
    parser.add_argument("--lang", default=DEFAULT_LANG, help="语言，默认 zh-CN")
    parser.add_argument("--base", help="API 根地址，默认 https://api.fofa.info/v1/")
    parser.add_argument("--param", action="append", default=[],
                        help="raw 模式下的额外参数，格式 key=value，可重复")
    parser.add_argument("--pretty", action="store_true", help="格式化输出")
    args = parser.parse_args()

    client = FofaClient(base=args.base, lang=args.lang)

    try:
        if args.action == "stats":
            if not args.query:
                parser.error("stats 需要 --query")
            result = client.stats(args.query, args.filter_type)
        elif args.action == "tip":
            if not args.query:
                parser.error("tip 需要 --query")
            result = client.tip(args.query)
        elif args.action == "fraud":
            if not args.query:
                parser.error("fraud 需要 --query")
            result = client.fraud_count(args.query, args.filter_type)
        elif args.action == "profile":
            result = client.profile()
        elif args.action == "perm":
            result = client.permissions()
        else:  # raw
            path = args.param[0] if args.param and "=" not in args.param[0] else "search/stats"
            params = {}
            for item in args.param:
                if "=" in item:
                    k, v = item.split("=", 1)
                    params[k] = v
            result = client.request(path, params)
    except RuntimeError as ex:
        print(f"请求失败: {ex}", file=sys.stderr)
        sys.exit(1)

    print(json.dumps(result, ensure_ascii=False, indent=2 if args.pretty else None))


if __name__ == "__main__":
    main()
