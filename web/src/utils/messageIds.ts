/** Regex source for the WeChat message id prefixes: `wx3:` and `wx4:`; collector plugins use either. */
export const WECHAT_ID_PREFIX = "wx[34]:";
const WECHAT_ID_RE = new RegExp(`^${WECHAT_ID_PREFIX}`);
/** Regex source for Slack message ids, `slack:<team>-<channel>-<ts>`; case matters. */
export const SLACK_ID = "slack:[A-Za-z0-9_-]+";
export const isWechatMessageId = (id: string): boolean => WECHAT_ID_RE.test(id);
