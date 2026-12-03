#!/usr/bin/env python3
"""批量查询示例：对多个 FOFA 语法批量获取统计。

用法:
  export FOFA_TOKEN='...' FOFA_COOKIE='...'
  python3 examples/batch_query.py
"""

import sys
from pathlib import Path

# 把项目根目录加入 sys.path，方便导入 fofa_client
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from fofa_client import FofaClient


def main():
    client = FofaClient()

    queries = [
        'app="Sub2API"',
        'app="nginx"',
        'port="8080" && country="CN"',
    ]

    print(f"{'查询语法':<40} {'结果数':>12} {'独立IP':>12}")
    print("-" * 68)
    for q in queries:
        try:
            data = client.stats(q).get("data", {})
            print(f"{q:<40} {data.get('size', 0):>12,} {data.get('distinct_ips', 0):>12,}")
        except Exception as ex:
            print(f"{q:<40} {'ERROR':>12} {str(ex)[:30]}")


if __name__ == "__main__":
    main()
