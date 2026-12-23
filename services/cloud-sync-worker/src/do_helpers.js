// 内部 DO 调用与 SQL 小工具（零外部依赖，兼容 Worker 与 Node 24 测试）。
export function queryRows(sql, query, ...params) {
  const cursor = sql.exec(query, ...params);
  if (!cursor) return [];
  if (Array.isArray(cursor)) return cursor;
  if (typeof cursor.toArray === "function") return cursor.toArray();
  return Array.from(cursor);
}

export function execSql(sql, query, ...params) {
  const cursor = sql.exec(query, ...params);
  if (cursor && typeof cursor.toArray === "function") {
    cursor.toArray();
  } else if (cursor && !Array.isArray(cursor) && typeof cursor[Symbol.iterator] === "function") {
    for (const _row of cursor) {
      // 消费游标，确保语句完整执行。
    }
  }
}

export function withTransaction(storage, fn) {
  if (storage && typeof storage.transactionSync === "function") {
    return storage.transactionSync(fn);
  }
  return fn();
}

export class SerialQueue {
  constructor() {
    this.tail = Promise.resolve();
  }

  run(fn) {
    const result = this.tail.then(fn, fn);
    this.tail = result.then(() => undefined, () => undefined);
    return result;
  }
}

export function internalJson(payload, status = 200) {
  return new Response(JSON.stringify(payload), {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": "no-store",
    },
  });
}
