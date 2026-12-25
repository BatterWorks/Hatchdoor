// `[[Note]]` and `[[Note|text]]` as a syntax of their own (#852).
//
// To Markdown, the inside of `[[Note|text]]` is a link in single brackets, so
// the inline preview drew it as a web link: accent-coloured text and the
// "external link" icon over what the wikilink extension draws. Read here
// first, it is a wikilink and nothing else, which leaves the drawing to that
// extension. `![[file]]` opens with `!` and never comes here.

import type { MarkdownConfig } from "@lezer/markdown";

import { WIKILINK_OPEN } from "../../../lib/markdown";
import { endLinksAround } from "./linkBrackets";

const BRACKET = "[".charCodeAt(0);
const WIKILINK = new RegExp(String.raw`^${WIKILINK_OPEN}[^\]]+\]\]`);

export const wikilinkSyntax: MarkdownConfig = {
  defineNodes: ["Wikilink"],
  parseInline: [
    {
      name: "Wikilink",
      before: "Link",
      parse(cx, next, pos) {
        if (next !== BRACKET || cx.char(pos + 1) !== BRACKET) {
          return -1;
        }
        const match = WIKILINK.exec(cx.slice(pos, cx.end));
        if (!match) {
          return -1;
        }
        endLinksAround(cx);
        return cx.addElement(cx.elt("Wikilink", pos, pos + match[0].length));
      },
    },
  ],
};
