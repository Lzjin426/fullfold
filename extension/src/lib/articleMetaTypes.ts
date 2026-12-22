/** 站点适配器自定义话题提取的回调类型（避免循环依赖）。 */
export type SiteTopicSource = (doc: Document) => string[];
