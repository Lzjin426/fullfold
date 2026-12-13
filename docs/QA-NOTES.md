# Fullfold 开发排障手册（QA Notes）

本文件收录开发与验收中踩过的坑和验证做法，按需查阅，不要求通读。新的坑沉淀到这里；全局记忆只保留偏好和指向本文件的指针。

## 截图与证据

- DPI 每台机器先实测（1.0 / 1.5 / 1.75 都出现过），以 `state.scale_factor` 为准。
- DPI-aware 截图：PNG 是物理像素，点击坐标是逻辑原点，换算不乘 scale。
- 截图坐标不要目测（显示端有缩放）：先 PIL 网格/色点扫描标定，再点击。
- 未声明 DPI 感知时截图会抓整张桌面：capture 后自检尺寸，verify 用尺寸断言兜底。
- 前后对比图拼成一张对照图：每状态一张、明暗成对、左改前右改后，存 PNG 给绝对路径并代开文件夹。
- 证据放仓库外持久目录 `fullfold-evidence/`（或 docs/evidence-<批>/）；截图 md5 与日志写次数要对得上。
- 门禁日志末行必须自带 `CHECK_EXIT`，不写侧文件、不走管道。

## 电脑控制（Computer Use）

- 合成 Esc 误判会强制收回合；Windows 合成 `Ctrl+.` 不触发，标点类快捷键留真键盘复核（`FDL_SCRIPT` 可验）。
- CU `type_text` 只打 ASCII，中文用 `FDL_SCRIPT` 或剪贴板；快速输入可能吞字，文字证据走脚本。
- 置前被拒：ALT 轻点后重试，失败即停；前台是用户本人在操作时立即让位。
- 坐标以当次截图宽高换算，每次坐标动作前重新取 `get_window_state`。
- 点按钮没反应先怀疑坐标：小文本按钮/提示条文字容易点偏，像素扫描再点。
- 合成点击用 `click_until` 状态谓词重试（离位→到位→点→断言→重试）；悬停先 `SetCursorPos` 移真实光标。
- 窗口被遮挡：PrintWindow 离屏截图 + PostMessage 直投点击/wmove，绕过 z 序。

## 窗口与锁

- `window.lock` 90s TTL；活实例按 PID 排队；锁内 `pid=0` 不可信，以 tasklist 实活为准。
- 锁持有方约 30s 心跳续期；收尾在 finally 清自己的实例；不删他人锁。
- 同一时间只允许一人控制窗口，用户接管立即停。

## 断言与假失败

- 新断言必须能区分旧/新行为：先跑旧代码，确认旧红新绿。
- 隐藏祖先下 `getAnimations` 恒空 = 空转断言。
- 排序类断言锁「命中集合 + 行为」，不锁具体条目。
- 可见性断言用点击点的分数坐标同区差分，别用整视口比（容易裁到角落 diff=0 假失败）。
- 定位/滚动类断言要让目标在首屏外，否则 reveal 不滚动假失败。
- 逐帧断言先测帧率（采样间隔 ≤ 补间/4）；11fps 会制假跳变。
- 文字颜色证据量字形极值分位，别用区域中位（盒中位 = 底色）。
- 过渡态抓帧在输入结束后立即抓；等置前或等待就是稳定态，quick==settled 全同则本轮作废。
- 颜色面积统计用截图实测精确色（±0），不用近似色。

## 性能测量

- 冷启动/重建数字先分首访与缓存态（首次访问含 AV 扫描等一次性成本）。
- 性能 A/B 基线 exe 先留副本；旧/新对比用同一驱动双模式（`E2E_BIN` / `MODE` 切两枚 exe）。
- 绝对帧耗超标先区分代码回退与测量节奏；整体性能结论给分口径实测 + 标来源。

## 数据与库

- 超限类回归数据必须越过旧阈值（如 SQLite 变量上限 32766，用 33.5k 样本）。
- 脚本验证会高估通过率；能用 harness drop 自测就不甩手工步骤。
- 每分支只做定点真机 + 数据证据；合并后推送前按清单集中验收。
- 复用旧截图作交付证据时，附代码等价性出处（diff 区间为空 / 文件逐字节一致）与复核命令。

## 其他取证细节

- PageDown 位移不稳时用色标驱动滚动；重开断言先切走再回来。
- 像素断言按设备像素取整（DPR 会变）；灯箱取证用单击不用双击。
- 覆盖层/选中态断言要证明内容仍可读，不能只锁颜色值。
- 全屏 Esc 分两段：先清选区再退出；assets 表 CLI `path_forbidden` 属设计。
- overlay 拖动分步 down/dragto/up；`run.py` 复制库+state 按库路径哈希。
- 视觉基线回退用反向 Edit（勿 `git stash` 整文件，会吞整批改动）；before/after 重建必带 devtools 特性。
- 基线 A/B 可同 worktree 差分编译；旧/新对比用同一驱动双模式（`E2E_BIN` / `MODE` 切两枚 exe）。
- 拖动要看过程闪抖；拖拽批次先造拆合历史。
- 置前被拒报 SKIP 非 FAIL；区分「断言锁旧实现缺失动作」与真实回归。
- 双向组反转断言用 sorted 端点区间；滚动预取按 mid/quick/settled 三帧，收益按停滚恢复报。
- 灯箱截图亮度阈值放宽；过渡态在输入结束立即抓帧。

## 多线编排（主控）

- 可见会话推理中断按现场续跑不重建；内置会话工具断开时请用户在原会话发「继续」或授权接手。
- 多会话「断了」= idle 断点：批量 `wait(timeout 0)` 后按 lastAssistantText 逐线发续跑消息。
- 回合在等后台测试/编译时结束不会自动续轮：挂定时复查并主动发「继续」。
- 执行线回合卡死在 TaskStop 等调用（running 但 revision 冻结、activeTurnId 悬置）：`stop_chat_session` 返回 interrupted 后发「已中止+自包含续跑」收口，不重建不接管。
- 补发消息后的回合回调不可靠：`wait(timeout 0)` + 定时器 + worktree 实况三件套。
- 契约须写明本地提交，否则执行线停在未提交；缺提交发消息让原会话补收尾，不接管。
- 播报前核对会话/worktree/分支三件套；派发与收口按清单核对，不齐不播报。
- 窄复核 brief = 编号不变量逐条 [过]/[阻断] + 最小修法，限 350 字；宽 brief 会烧尽回合。
- 派发后挂常驻看门狗、契约要求单回合跑完（过夜卡死教训）；长任务每 10 分钟报一行进度。
- 不自动重挂常驻 Monitor（用户明确叫停）；对话关闭会杀 Monitor，重开后先核现场再重挂。
- 后台 reviewer 超 10 分钟或转录冻结即停，换前台窄复核收口；可见评审会话可等约 20 分钟。
- 整合队列一次只合一条：基线不对→停手报现场（main/分支/分叉基点）等授权，在 worktree 内 rebase→ff；机械冲突（相邻新增）保留双方，语义冲突 abort 报 owner。
- 合并/推送前先 fetch 核远端分叉；推送后 `ls-remote` 核对远端 == HEAD。
- 合并批次终结判定用实况四项：门禁日志末行 CHECK_EXIT + main HEAD + worktree 计数 + git status，不等整合总结回调。
- 门禁后台结束回合已冷、回调丢失：令线自查日志末行 CHECK_EXIT，绿则续跑终验；无日志带 `--install` 重跑。
- 派发前数活跃工作树，封顶 6。

## Qoder 工具与回调

- `create_chat_session` 批量并行带 title 会报 unexpected parameter → 去 title 重试（单发带 title 正常）。
- `create_chat_session` 偶拒 workspaceId → 省略，继承当前工作区重发。
- `create_chat_session` 不接受 sessionRef。
- `send_message_to_chat_session` 必填参数名是 `prompt`（传 message 报 missing required property）。
- Monitor 30 分钟硬上限，到期重挂；旧实例的「终止未确认」failed 回调无害。
- 监督回调 Turn ID 可能滞后；成功/失败回调可能重复投递（同一 Turn 连收 3 次）→ 按 Turn ID 去重；用工作树三行探针（HEAD / dirty 数 / 最新证据）判进展。
- 委派回合内禁向第三方会话转发消息；`list_chat_sessions` 三态（cold/ready/running）可给 idle 线分诊；`send_message` 唤醒 cold 返回 opening。
- `manage_app_agent` 仅 3 个示例 agent、update 需双 revision 且 changes 禁 name。
- 内置浏览器后台标签懒加载不触发、未激活视口为 0、`evaluate filePath` 输出需 JSON.parse。
