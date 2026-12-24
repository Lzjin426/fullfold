# Fullfold Telemetry & Update Relay Worker

单个 Cloudflare Worker + D1（免费套餐）承载两个只读/轻写入能力，规划挂在自有域名
`api.fullfold.xyz`（避免大陆访问 `workers.dev` 不稳定）：

| 路由 | 方法 | 作用 |
|---|---|---|
| `/v1/telemetry` | `POST` | 匿名每日白名单计数上报；按 `(day, install_id)` 幂等 `MAX` 合并 |
| `/v1/latest.json` | `GET` | 边缘缓存（10 分钟）中转 GitHub Releases 最新版清单，供桌面端检查更新；GitHub API 失败（限流/无 Token）时自动回退公开网页 `/releases/latest` + `/releases/expanded_assets/<tag>`，全程无需 Token |
| `/v1/stats` | `GET` | `Authorization: Bearer <STATS_READ_TOKEN>` 保护的只读聚合统计 |

## 隐私红线

- **绝不记录、不存储用户 IP**：不读取 `CF-Connecting-IP` / `X-Forwarded-For`，不写日志，
  schema 中也没有任何 IP 字段；
- `/v1/telemetry` 只接受固定 schema：`day`、`install_id`（UUID v4）、`version`、`os`、
  `arch`、`locale` 与 7 个白名单非负整数计数（`app_open`、`clip_save`、`image_save`、
  `export_quiet`、`export_obsidian`、`external_vault_open`、`search_open`）；
  未知字段、自由文本、路径、URL、标题与超长请求一律拒绝；
- 重复上报对每个计数取 `MAX(已有, 新值)`：网络重试不会多算，当天首次打开也一定计入；
- `/v1/latest.json` 的更新检查计数只读可选的 `X-Fullfold-Version` / `X-Fullfold-OS` /
  `X-Fullfold-Arch` 三个头，聚合到独立的 `daily_update_checks` 表，不存 `install_id`，
  与匿名使用统计口径完全分离；非法头值统一记为 `unknown`。

## 本地自动化测试（不联网）

```bash
cd services/telemetry-worker
npm test
```

测试使用 Node 24 内置 `node:sqlite` 执行真实 `schema.sql`，覆盖幂等 `MAX` 合并、
非法字段/超长/自由文本拒绝、IP 零存储、边缘缓存命中与回源、`STATS_READ_TOKEN` 鉴权、
聚合更新计数与 `/v1/stats` 全部指标。无需安装任何 npm 依赖。

## 部署步骤（需主控复核后手动执行）

```bash
cd services/telemetry-worker
npx wrangler d1 create fullfold-telemetry
#   把输出的 database_id 填入 wrangler.toml（替换占位值）
npx wrangler d1 execute fullfold-telemetry --remote --file=./schema.sql
npx wrangler secret put STATS_READ_TOKEN   # 至少 32 位随机串，绝不入库
npx wrangler deploy
```

`STATS_READ_TOKEN` 只存在 Worker Secret 中，绝不要写进 `wrangler.toml` 或任何提交文件。

## 查看统计

```bash
export FULLFOLD_STATS_TOKEN="<与 Worker Secret 相同的只读 Token>"
python3 scripts/telemetry_stats.py
```
