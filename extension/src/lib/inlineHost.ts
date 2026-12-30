import { extensionEdition } from './edition';

// 两版脚本有各自的 JS 环境，但共享页面 DOM。旧正式版会删除所有带原属性的宿主。
export const DEV_INLINE = extensionEdition() === 'dev';
const releaseHost = 'data-fullfold-inline-host';
const devHost = 'data-fullfold-inline-dev-host';
export const HOST_ATTR = DEV_INLINE ? devHost : releaseHost;
export const OWN_HOST = `[${HOST_ATTR}]`;
export const RELEASE_HOST = `[${releaseHost}]`;
export const ALL_HOSTS = `${RELEASE_HOST},[${devHost}]`;
