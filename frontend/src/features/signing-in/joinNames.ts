/** "tomas, wim and lotte", as words. `ListOf` draws the same. */
export const joinNames = (names: string[]): string =>
  names.length < 2
    ? names.join("")
    : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
