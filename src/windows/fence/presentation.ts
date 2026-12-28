/** DeskBox title actions keep their slot while fading and overflow as a group. */
export function usesNarrowActions(width: number, count = 3, button = 22, font = 12) {
  return width > 0 && width < count * button + (count - 1) * 2 + 3 * font + 26;
}

/** Secondary columns disappear before they can squeeze the file name. */
export function detailColumns(width: number) {
  return { date: width >= 420, type: width >= 520, size: width >= 620 };
}
