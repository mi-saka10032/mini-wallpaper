/** 从完整文件名拆出「可编辑主体」与「固定后缀」。
 *
 * 只取最后一段扩展名：archive.tar.gz → { stem: "archive.tar", ext: ".gz" }。
 * 点开头且只有一个点（.gitignore）视为无后缀，整体可编辑。
 * 这里不引入第三方库：需求边界窄，正则已覆盖全部输入形态。
 */
export function splitFileName(name: string): { stem: string; ext: string } {
  const match = /\.[^./\\]+$/.exec(name);
  if (!match || match.index === 0) return { stem: name, ext: "" };
  return { stem: name.slice(0, match.index), ext: match[0] };
}
