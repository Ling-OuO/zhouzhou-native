// Match the native console's count of user-visible characters.
export const songTitleLimit = 20;
const segmenter = new Intl.Segmenter('zh', { granularity: 'grapheme' });

export function titleLength(title) {
  return Array.from(segmenter.segment(title.trim())).length;
}

export function clipTitle(title) {
  const text = title.trim();
  let count = 0;
  for (const part of segmenter.segment(text)) {
    if (count === songTitleLimit) return text.slice(0, part.index).trimEnd();
    count++;
  }
  return text;
}
