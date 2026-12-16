/**
 * 当前内容脚本文档实例的随机令牌（每次注入/每个新文档重新生成）。
 * 后台截图前后通过 MSG_CONTENT_PING 核对它，用来确认应答的仍是同一个文档，
 * 防止同网址重载或扩展重载后旧内容脚本的截图请求截到新页面。
 */
export const CONTENT_DOCUMENT_TOKEN = `${Date.now().toString(36)}-${Math.random()
  .toString(36)
  .slice(2)}-${Math.random().toString(36).slice(2)}`;
