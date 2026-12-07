# tuxia-core 接口（冻结）

界面线只依赖本文件列出的类型和 `Backend` trait。核心库未就绪时，界面线在
`crates/app/src/fake.rs` 写一个 `FakeBackend` 顶着，集成时换成真实现，其余代码不动。

改动本文件要主控同意。

## 类型

```rust
pub type ItemId = String;    // 形如 cap_01j9x2k4m8q0r3s5t7v9w1y3z4
pub type FolderId = String;  // 形如 fld_01j9x2k4m8q0r3s5t7v9w1y3z4

pub struct LibraryInfo {
    pub root: PathBuf,
    pub id: String,
    pub name: String,
}

pub struct Counts {
    pub all: usize,
    pub favorite: usize,
    pub uncategorized: usize,
    pub untagged: usize,
    pub trashed: usize,
}

/// 网格用，不读整份 item.json。
pub struct ItemSummary {
    pub id: ItemId,
    pub title: String,
    pub ext: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub added_at: i64,      // unix 毫秒
    pub favorite: bool,
    pub tags: Vec<String>,
    pub palette: Vec<String>, // "#RRGGBB"，最多 8 个
}

pub struct Item {
    pub id: ItemId,
    pub title: String,
    pub note: String,
    pub tags: Vec<String>,
    pub folders: Vec<FolderId>,
    pub favorite: bool,
    pub added_at: i64,
    pub original_filename: String,
    pub ext: String,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub sha256: String,
    pub palette: Vec<String>,
    pub source_path: Option<String>,
    pub source_url: Option<String>,
    pub deleted_at: Option<i64>,
}

pub struct Exif {
    pub camera: Option<String>,
    pub lens: Option<String>,
    pub taken_at: Option<String>,  // "2026-10-07 15:55"
    pub iso: Option<u32>,
    pub aperture: Option<String>,  // "f/2.8"
    pub shutter: Option<String>,   // "1/250 s"
    pub focal: Option<String>,     // "35 mm"
}

pub struct Folder {
    pub id: FolderId,
    pub name: String,
    pub parent: Option<FolderId>,
    pub item_count: usize,
}

pub struct TagCount { pub name: String, pub count: usize }

pub struct Filter {
    pub text: String,        // 标题、备注、标签、原文件名、来源链接
    pub favorite: bool,      // 只看收藏
    pub uncategorized: bool, // 不属于任何文件夹
    pub untagged: bool,      // 没有任何标签
    pub tags: Vec<String>,   // 同时满足（AND）
    pub folders: Vec<FolderId>, // 含子文件夹
    pub colors: Vec<String>, // "#RRGGBB"，与色板中任一色接近即命中
    pub exts: Vec<String>,   // 小写，不带点
    pub trashed: bool,       // true 只看回收站
}

pub enum Sort { AddedDesc, AddedAsc, TitleAsc, TitleDesc, SizeDesc, SizeAsc }

pub struct Page {
    pub items: Vec<ItemSummary>,
    pub total: usize,   // 满足条件的总数，不等同本页数量
}

pub enum ImportSource {
    Paths(Vec<PathBuf>),
    Bytes { bytes: Vec<u8>, filename: String },
}

pub struct ImportProgress {
    pub done: usize,
    pub total: usize,
    pub current: String,
    pub duplicates: usize,
    pub failed: usize,
}

pub struct ImportReport {
    pub imported: usize,
    pub duplicates: usize,
    pub failed: Vec<(String, String)>, // (文件名, 原因)
}

/// 只改传了 Some 的字段；add_tags / remove_tags 与 tags 互斥。
pub struct Patch {
    pub title: Option<String>,
    pub note: Option<String>,
    pub tags: Option<Vec<String>>,
    pub add_tags: Vec<String>,
    pub remove_tags: Vec<String>,
    pub folders: Option<Vec<FolderId>>,
    pub favorite: Option<bool>,
}
```

## trait

```rust
pub trait Backend {
    fn info(&self) -> LibraryInfo;
    fn counts(&self) -> Result<Counts>;

    fn query(&self, filter: &Filter, sort: Sort, offset: usize, limit: usize) -> Result<Page>;
    fn item(&self, id: &ItemId) -> Result<Item>;
    fn exif(&self, id: &ItemId) -> Result<Exif>;

    fn import(
        &self,
        sources: Vec<ImportSource>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<ImportReport>;

    fn patch(&self, id: &ItemId, patch: &Patch) -> Result<Item>;
    fn patch_many(&self, ids: &[ItemId], patch: &Patch) -> Result<()>;

    fn trash(&self, ids: &[ItemId]) -> Result<()>;
    fn restore(&self, ids: &[ItemId]) -> Result<()>;
    fn empty_trash(&self) -> Result<usize>;

    fn tags(&self) -> Result<Vec<TagCount>>;
    fn folders(&self) -> Result<Vec<Folder>>; // 扁平，父子靠 parent 字段
    fn create_folder(&self, name: &str, parent: Option<&FolderId>) -> Result<Folder>;
    fn rename_folder(&self, id: &FolderId, name: &str) -> Result<Folder>;
    fn delete_folder(&self, id: &FolderId) -> Result<()>; // 只删文件夹，不删图
    fn move_folder(&self, id: &FolderId, new_parent: Option<&FolderId>) -> Result<Folder>;

    /// 返回缩略图缓存文件路径，必要时同步生成。同一张图并发调用要串行化。
    fn thumbnail(&self, id: &ItemId, px: u32) -> Result<PathBuf>;

    /// 库目录被外部改动后重建索引；启动时若索引缺失也会调用。
    fn rescan(&self, progress: &mut dyn FnMut(ImportProgress)) -> Result<()>;
}
```

## 往文章正文插入内容

```rust
pub enum InsertPosition {
    Before(usize), // content.md 字节偏移；插到包含它的块之前（传选区起点）
    After(usize),  // 插到包含它的块之后（传选区终点）
    End,           // 追加到文末
}

pub enum InsertContent {
    Text(String),          // 原样 Markdown，作独立段落，不转义
    GalleryItem(ItemId),   // 图库图片或视频，复制进文章目录
    ImageBytes(Vec<u8>),   // 例如剪贴板图片，统一存 PNG
}

pub enum InsertKind { Text, Image, Video }

/// item.json 的 `inserts` 数组元素；`Item::inserts` 同此。旧 item.json 缺该字段时为空。
pub struct ArticleInsert {
    pub id: String,           // ins_...
    pub kind: InsertKind,
    pub markdown: String,     // 插入的原始 Markdown 块（不含分隔空行）
    pub file: Option<String>, // files/inline/<sha8>.<ext> 或 files/video/<sha8>.<ext>
    pub offset: usize,        // 块起点，仅作删除定位提示
    pub created_at: i64,
    pub owned: bool,          // 素材文件由这次插入新建；复用原有文件时为 false
}

// Backend 新增（默认实现返回 Unsupported）
fn insert_into_article(&self, article_id: &ItemId, position: InsertPosition, content: InsertContent) -> Result<Item>;
fn remove_article_insert(&self, article_id: &ItemId, insert_id: &str) -> Result<Item>;
```

- 块按空行切分，代码块内空行不切；选区在代码块、表格、列表里时插到整块之外。插入块前后各恰好一个空行。
- 图片存 `files/inline/<sha8>.<ext>`，正文写 `![](...)`；阅读器无法显示的格式转 PNG，转不了返回 `Unsupported`。
  视频存 `files/video/<sha8>.<ext>`（先 `probe`），正文写独占一行的 `[▶ name](...)`。同 sha 只存一份。
- 高亮偏移随插入右移、随删除逆向回移；正文全文索引同步更新。不改 `snapshot.html`。
- 删除按文本匹配移除块与分隔空行，正文逐字节复原；素材文件只在由插入新建（`owned`）且 `content.md` 与 `snapshot.html` 都不再引用时删除，同文件的其它插入记录会接过所有权；找不到块时只删记录。
- 目标不存在或不是文章返回 `NotFound`；素材既不是图片也不是视频返回 `Unsupported`，正文不变。

## 约定

- 所有方法都是阻塞调用；界面线负责放到后台线程，不允许在渲染线程里直接调用导入或 `thumbnail`。
- 错误类型 `CoreError`（`thiserror`），至少有 `NotFound`、`Io`、`Unsupported`、`Corrupt`、`Locked` 五个变体；界面只按这五类给提示。
- `thumbnail` 的 `px` 只接受 256 / 512 / 1024 三档，其它值由实现就近取整。
- 导入是唯一有副作用的批量操作：进度回调每张至少一次，失败不中断整批。
- 任何写盘都是「临时文件 → fsync → 原子改名」，不允许原地覆盖。
- 同一张图（sha256 相同）重复导入只返回 duplicates，不新增条目。
