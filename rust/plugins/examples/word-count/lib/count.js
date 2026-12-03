// 纯函数模块：不依赖 inkcove，便于在 Node 中单独测试（node -e "console.log(require('./lib/count').count('你好 world'))"）。

/** 统计汉字、英文单词和段落。Markdown 语法符号不计入。 */
function count(markdown) {
  const text = String(markdown)
    .replace(/^---\n[\s\S]*?\n---\n/, '') // frontmatter
    .replace(/```[\s\S]*?```/g, '') // 代码块
    .replace(/[#>*_`~\-[\]()!|]/g, ' ');
  const han = (text.match(/[㐀-鿿豈-﫿]/g) || []).length;
  const words = (text.match(/[A-Za-z0-9]+(?:['’-][A-Za-z0-9]+)*/g) || []).length;
  const paragraphs = String(markdown)
    .split(/\n\s*\n/)
    .filter((block) => block.trim().length > 0).length;
  return { characters: han + words, han, words, paragraphs };
}

module.exports = { count };
