//! 云同步设置与状态词典。

pub(super) const ENTRIES: &[(&str, &str)] = &[
    (
        "正在验证连接并准备同步…",
        "Verifying connection and preparing to sync…",
    ),
    ("正在拉取云端变更…", "Pulling changes from the cloud…"),
    (
        "正在重试被隔离的超限条目…",
        "Retrying isolated oversized items…",
    ),
    ("创建云端图库", "Create cloud library"),
    ("加入已有云端图库", "Join existing cloud library"),
    ("连接并同步", "Connect and sync"),
    ("重试失败项", "Retry failed items"),
    ("https://example.com/", "https://example.com/"),
    ("存储桶名称", "Bucket name"),
    ("用户名 / Access Key ID", "Username / Access Key ID"),
    ("密码 / Secret Key", "Password / Secret Key"),
    ("会话令牌（可选）", "Session token (optional)"),
    ("确认创建云端图库", "Create cloud library?"),
    ("确认加入已有云端图库", "Join existing cloud library?"),
    ("确认连接并同步", "Connect and sync?"),
    ("确认重试失败项", "Retry failed items?"),
    (
        "范围：当前图库的全部条目元数据（标题、标签、文件夹/收藏夹等）、文章正文，以及条目目录内的非视频附件（封面、图片、配图与离线页面等）。普通视频原件和实况照片的伴生视频不会上传（视频仅同步元数据，实况静图按普通图片同步）。不包含只读外部图库、iCloud 照片、本机设置、凭据或同步缓存。",
        "Scope: all item metadata (titles, tags, folders/favorites and similar), article text, and non-video attachments inside item folders (covers, images, inline media and offline pages). Regular video originals and live-photo companion videos are not uploaded (videos sync metadata only; the still image of a Live Photo syncs as a normal image). Read-only external libraries, iCloud Photos, local settings, credentials and sync caches are excluded.",
    ),
    (
        "方向：双向同步。先合入云端已有内容，再把本机变更分批上传；若远端属于其他图库会拒绝，不覆盖。",
        "Direction: two-way sync. Existing cloud content is merged first, then local changes upload in batches. A remote belonging to another library is rejected and never overwritten.",
    ),
    (
        "方向：加入已有云端图库并把云端内容拉取到当前空图库，不覆盖云端已有内容；之后双向同步。",
        "Direction: join an existing cloud library and pull its content into this empty library without overwriting the cloud; two-way sync continues afterward.",
    ),
    (
        "方向：双向同步。先拉取云端变更，再分批上传本机变更；冲突会保留双方原稿。",
        "Direction: two-way sync. Cloud changes are pulled first, then local changes upload in batches; both sides of a conflict keep their originals.",
    ),
    ("确认创建", "Create"),
    ("确认加入", "Join"),
    ("正在只读测试连接…", "Testing connection (read-only)…"),
    (
        "连接成功（只读检查，未写入云端，未开启自动同步）",
        "Connection succeeded (read-only check; nothing written to the cloud; automatic sync remains off)",
    ),
    ("同步方式", "Sync method"),
    (
        "凭据默认仅保存在本次会话内存，不写入磁盘、图库或日志；关闭应用后需重新输入。连接成功后可由你选择允许系统安全保存，用于重启后自动同步。",
        "Credentials stay in memory for this session by default and are never written to disk, the library or logs; re-enter them after closing the app. After connecting, you can choose to allow secure system storage for automatic sync after restart.",
    ),
    ("服务器地址", "Server URL"),
    ("服务地址", "Server URL"),
    ("用户名（可选）", "Username (optional)"),
    ("密码", "Password"),
    ("存储桶", "Bucket"),
    ("区域", "Region"),
    ("对象前缀", "Object prefix"),
    ("冲突原稿", "Conflict originals"),
    ("正在读取冲突原稿…", "Loading conflict originals…"),
    ("没有待处理的冲突原稿", "No conflict originals to resolve"),
    ("采用此原稿", "Use this original"),
    (
        "采用后会作为新的本地标题变更，在下次同步上传并清除冲突。",
        "Using it records a new local title change that uploads on the next sync and clears the conflict.",
    ),
    ("打开原稿", "Open original"),
    (
        "两份原稿均已保留，不会自动覆盖；可打开核对后手动整理。",
        "Both originals are kept and never overwritten automatically. Open them to compare and resolve manually.",
    ),
    ("尚未成功同步", "Not synced successfully yet"),
    ("已启用同步", "Sync enabled"),
    ("尚未启用同步", "Sync not enabled"),
    ("云同步连接", "Cloud sync connection"),
    ("上次成功", "Last successful sync"),
    ("没有待处理变更", "No pending changes"),
    ("进度与待处理", "Progress and pending"),
    ("自动同步", "Automatic sync"),
    ("同步中…", "Syncing…"),
    ("立即同步", "Sync now"),
    (
        "断开后仅移除本机连接配置与本次会话凭据，不删除本地图库、条目或同步状态，也不会删除云端内容。需要同步时可重新输入凭据连接。",
        "Disconnecting removes only the local connection settings and this session's credentials. It does not delete the local library, items, sync state or cloud content; re-enter credentials to sync again.",
    ),
    (
        "演示数据不支持云同步",
        "Cloud sync is unavailable in demo mode",
    ),
    (
        "打开本地图库后可配置云同步",
        "Open a local library to configure cloud sync",
    ),
    (
        "外部只读图库与 iCloud 照片不能启用云同步",
        "Cloud sync cannot be enabled for read-only external libraries or iCloud Photos",
    ),
    ("云同步", "Cloud sync"),
    (
        "凭据默认仅保存在本次会话内存，重新输入后才能继续同步。已保存的连接范围与图库不会改变。",
        "Credentials stay in memory for this session by default. Re-enter them to continue syncing; the saved scope and library stay unchanged.",
    ),
    (
        "已保存连接配置 · 等待本次会话凭据",
        "Connection saved · waiting for credentials in this session",
    ),
    ("重新连接并同步", "Reconnect and sync"),
    ("云端拒绝了当前凭据，自动同步已暂停。", "The cloud service rejected your credentials. Automatic sync is paused."),
    ("云端拒绝了当前凭据。", "The cloud service rejected your credentials."),
    ("请选择「断开连接」，输入新凭据，再点「连接并同步」。", "Choose Disconnect, enter new credentials, then choose Connect and sync."),
    ("连接成功后，请重新开启「系统安全保存」和「自动同步」。", "Once connected, turn on secure credential storage and automatic sync again."),
    (
        "只有空图库可以加入已有云端图库；非空图库会被安全拒绝，不写入云端。错库或损坏库头同样拒绝。",
        "Only an empty library can join an existing cloud library. Non-empty libraries are rejected without writing to the cloud, as are wrong or corrupt remote library headers.",
    ),
    (
        "正在上传本地变更（第 {} 批）…",
        "Uploading local changes (batch {})…",
    ),
    ("图库：{}（ID {}）", "Library: {} (ID {})"),
    ("位置：{}", "Location: {}"),
    ("远端：{} · {}", "Remote: {} · {}"),
    ("远端：{}", "Remote: {}"),
    (
        "自动同步已保存为开启；本会话重新连接前不会联网，连接成功后恢复。",
        "Auto sync is saved as on; it stays offline until you reconnect in this session, then resumes.",
    ),
    ("标题冲突：{}", "Title conflict: {}"),
    ("当前展示：{}", "Current title: {}"),
    ("附件冲突副本：{}", "Attachment conflict copy: {}"),
    (
        "上传 {} 批 / 拉取 {} 批 · 新增 {} · 更新 {} · 冲突 {}",
        "Uploaded {} batches / pulled {} batches · new {} · updated {} · conflicts {}",
    ),
    (
        "待处理 {} 项（其中被隔离 {} 项）",
        "{} pending ({} isolated)",
    ),
    (" · 进行中批次 {}", " · batch {} in progress"),
    (
        "连接失败，将在约 {} 秒后进行第 {} / {} 次自动重试",
        "Connection failed; automatic retry {1} / {2} in about {0} seconds",
    ),
    (
        "尚未连接 · 将使用 {} 创建或加入云端图库",
        "Not connected · using {} to create or join a cloud library",
    ),
    (
        "请先连接云端并保存本次会话凭据",
        "Connect to the cloud and keep credentials in this session first",
    ),
    (
        "已开启自动同步：运行期间每两分钟轻查云端",
        "Automatic sync enabled. Checks the cloud every two minutes while running.",
    ),
    (
        "已关闭自动同步，不会在后台自动联网",
        "Automatic sync disabled; no background network activity",
    ),
    (
        "已断开云同步连接，本地图库与文件未删除",
        "Cloud sync disconnected; local library and files were not deleted",
    ),
    ("云同步完成", "Cloud sync complete"),
    (
        "同步发现冲突，已保留双方原稿",
        "Sync found conflicts; both originals were kept",
    ),
    ("云同步未完成", "Cloud sync did not complete"),
    (
        "已采用所选标题原稿，将在下次同步上传",
        "Selected title original applied; it will upload on the next sync",
    ),
    ("请填写服务器地址", "Enter a server URL"),
    ("请填写存储桶名称", "Enter a bucket name"),
    ("请填写 Access Key ID", "Enter the Access Key ID"),
    ("请填写 Secret Key", "Enter the Secret Key"),
    ("原稿 {}：{}", "Original {}: {}"),
    ("{} · {} · {} 字节", "{} · {} · {} bytes"),
    (
        "S3 · {} · 桶 {} · 区域 {} · 前缀 {}",
        "S3 · {} · bucket {} · region {} · prefix {}",
    ),
    (
        "自动同步默认保持关闭；连接成功后不会自动保存凭据，可由你选择允许系统安全保存后再手动开启自动同步。",
        "Auto sync stays off by default. Credentials are never saved automatically after connecting; you can choose to allow secure system storage and then turn on auto sync.",
    ),
    (
        "网页演示不支持云同步",
        "Web demo does not support cloud sync",
    ),
    (
        "正在从系统安全存储读取本图库凭据…",
        "Reading this library's credentials from secure system storage…",
    ),
    ("系统安全保存", "Secure system storage"),
    (
        "正在保存到系统安全存储…",
        "Saving to secure system storage…",
    ),
    (
        "已允许：凭据保存在本机系统安全存储（按 Fullfold 版别、图库、本机实例与规范化服务目标隔离），用于重启后自动连接；不会写入磁盘配置、图库或日志。关闭将删除本机该凭据并停止自动同步。",
        "Allowed: credentials are stored in this device's secure system storage (isolated by Fullfold edition, library, local installation and normalized service target) to reconnect after restart. They are never written to disk settings, the library or logs. Turning this off deletes the stored credential and stops automatic sync.",
    ),
    (
        "凭据不会自动保存。允许后将写入本机系统安全存储，用于重启后自动连接；不会写入磁盘配置、图库或日志。",
        "Credentials are never saved automatically. If allowed, they are stored in this device's secure system storage for automatic connection after restart and never written to disk settings, the library or logs.",
    ),
    (
        "需先允许系统安全保存凭据。开启后合并本机改动，启动或切回时检查，运行期间每两分钟轻查云端；断线有界重试。",
        "Allow secure system storage first. Automatic sync batches local changes, checks on launch or window activation, and checks the cloud every two minutes while running. Connection retries are limited.",
    ),
    (
        "请等待系统安全保存完成后，再开启自动同步。",
        "Wait until secure system storage finishes saving before enabling automatic sync.",
    ),
    (
        "开启后合并本机改动，启动或切回时检查，运行期间每两分钟轻查云端；断线有界重试。",
        "Batches local changes, checks on launch or window activation, and checks the cloud every two minutes while running. Connection retries are limited.",
    ),
    (
        "断开后将移除本机连接配置、本次会话凭据，并删除系统安全存储中本图库对应的凭据；不删除本地图库、条目或同步状态，也不会删除云端内容。需要同步时可重新输入凭据连接。",
        "Disconnecting removes the local connection settings and this session's credentials, and deletes this library's credential from secure system storage. It does not delete the local library, items, sync state or cloud content; re-enter credentials to sync again.",
    ),
    ("正文冲突副本：{}", "Body conflict copy: {}"),
    ("所在位置：{}", "Location: {}"),
    ("正在读取正文原稿…", "Loading body original…"),
    ("查看正文原稿", "View body original"),
    (
        "正文原稿只在应用内以只读方式显示并保留原文，不会自动用系统程序打开；可在文件夹中定位后手动整理。",
        "The body original is shown read-only inside the app with its original text preserved. It is never opened automatically with a system program; reveal it in the folder for manual handling.",
    ),
    (
        "两份原稿均已保留，不会自动覆盖，也不会自动用系统程序打开云端附件；可在文件夹中定位后手动整理。",
        "Both originals are kept and never overwritten automatically. Cloud attachments are never opened automatically with a system program; reveal them in the folder for manual handling.",
    ),
    (
        "需要重新授权：系统安全存储授权被拒绝，已停止自动读取；请重新输入凭据手动连接，连接后可再次选择系统安全保存。",
        "Re-authorization required: secure system storage access was denied and automatic reading stopped. Re-enter credentials to connect manually, then choose secure system storage again.",
    ),
    (
        "需要重新授权：系统安全存储不可用，已停止自动读取；请重新输入凭据手动连接，连接后可再次选择系统安全保存。",
        "Re-authorization required: secure system storage is unavailable and automatic reading stopped. Re-enter credentials to connect manually, then choose secure system storage again.",
    ),
    (
        "需要重新授权：系统安全存储中的本图库凭据已失效或与当前服务不匹配，请重新输入凭据手动连接并重新选择系统安全保存。",
        "Re-authorization required: this library's stored credential is invalid or does not match the current service. Re-enter credentials to connect manually and choose secure system storage again.",
    ),
    (
        "需要重新授权：系统安全存储读取失败，请重新输入凭据手动连接并重新选择系统安全保存。",
        "Re-authorization required: reading secure system storage failed. Re-enter credentials to connect manually and choose secure system storage again.",
    ),
    (
        "需要重新授权：系统安全存储中没有本图库可用的凭据，请重新输入凭据手动连接并在连接后重新选择系统安全保存。",
        "Re-authorization required: no usable credential for this library was found in secure system storage. Re-enter credentials to connect manually and choose secure system storage again.",
    ),
    (
        "系统安全存储授权被拒绝，未能保存凭据；本次仍可继续手动同步，稍后可重试开启。",
        "Secure system storage access was denied; credentials were not saved. Manual sync still works this session; you can retry later.",
    ),
    (
        "系统安全存储不可用，未能保存凭据；本次仍可继续手动同步，稍后可重试开启。",
        "Secure system storage is unavailable; credentials were not saved. Manual sync still works this session; you can retry later.",
    ),
    (
        "系统安全存储中的凭据删除失败，请稍后重试或在系统钥匙串中手动移除。",
        "Failed to delete the stored credential. Retry later or remove it manually in the system keychain.",
    ),
    (
        "当前连接目标与已保存配置不一致，请重新连接后再允许系统安全保存。",
        "The current connection target does not match the saved configuration. Reconnect before allowing secure system storage.",
    ),
    (
        "无法访问本机配置目录，不能写入系统安全存储；本次可继续手动同步。",
        "Cannot access the local configuration directory, so secure system storage cannot be written. Manual sync still works this session.",
    ),
    (
        "已关闭系统安全保存与自动同步",
        "Secure system storage and automatic sync are now off",
    ),
    (
        "已关闭系统安全保存并移除本机保存的凭据",
        "Secure system storage is off and the saved credential was removed",
    ),
    (
        "已允许系统安全保存；现在可以开启自动同步",
        "Secure system storage is allowed; automatic sync can now be enabled",
    ),
    (
        "已从系统安全存储恢复凭据并建立连接",
        "Credentials restored from secure system storage and connected",
    ),
    (
        "请先允许系统安全保存凭据，再开启自动同步",
        "Allow secure system storage before enabling automatic sync",
    ),
    (
        "请等待系统安全保存完成后再开启自动同步",
        "Wait until secure system storage finishes saving before enabling automatic sync",
    ),
    (
        "正在移除系统安全存储中的本机凭据…",
        "Removing this device's credential from secure system storage…",
    ),
];
