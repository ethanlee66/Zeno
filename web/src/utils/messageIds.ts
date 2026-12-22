/** Regex source for the WeChat message id prefixes: `wx3:` (queue / local snapshot) and `wx4:` (collector plugin). */
export const WECHAT_ID_PREFIX = "wx[34]:";
const WECHAT_ID_RE = new RegExp(`^${WECHAT_ID_PREFIX}`);
export const isWechatMessageId = (id: string): boolean => WECHAT_ID_RE.test(id);
