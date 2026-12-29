/** Title of a note made from a reply: its first heading, else the first of `names` that says something, else its first line. */
export function noteTitle(body: string, ...names: Array<string | undefined>): string {
  const heading = body.match(/^#{1,3}\s+(.+)$/m)?.[1]?.trim();
  const name = names.map((n) => n?.trim().split("\n")[0]).find(Boolean);
  const firstLine = body.trim().split("\n")[0].replace(/^[#>*\-\s]+/, "").trim();
  return (heading || name || firstLine || "Zeno").slice(0, 72);
}
