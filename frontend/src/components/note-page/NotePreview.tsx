import { useMemo } from "react";

import ReactMarkdown from "react-markdown";
import rehypeKatex from "rehype-katex";

import { parseFrontmatter } from "../../lib/markdown";
import { NOTE_SYNTAX_PLUGINS } from "../../lib/markdownSyntax";
import { hideComments } from "../../lib/noteComments";
import { extractMarkdownHeadings } from "../../lib/noteHeadings";
import { NoteProperties } from "./sections";
import { NoteEmbedContext } from "./noteEmbeds";
import { createNoteMarkdownComponents, noteUrlTransform } from "./renderers";
import { remarkHideQueryMarkers } from "./savedQueries";
import { ResolvedAssetsContext, useResolvedWikilinks } from "./wikilinks";
import type { VaultId } from "../../types";

const PREVIEW_REHYPE_PLUGINS = [rehypeKatex];
const PREVIEW_REMARK_PLUGINS = [...NOTE_SYNTAX_PLUGINS, remarkHideQueryMarkers];

/**
 * Render draft markdown exactly as the read view would, so the editor preview
 * matches the published result (frontmatter as properties, resolved wikilinks,
 * KaTeX, GFM). Search highlighting is intentionally omitted — it has no meaning
 * while editing.
 */
export function NotePreview({
  vaultId,
  vaultName,
  content,
  relativePath,
  slug,
}: {
  vaultId: VaultId;
  vaultName?: string;
  content: string;
  relativePath: string;
  /** The note being edited, which its embeds count cycles from (#699);
   * without it the preview draws note embeds as links. */
  slug?: string;
}) {
  const parsed = useMemo(() => parseFrontmatter(content), [content]);
  // Comments hidden the way the Reading view hides them (#573).
  const visibleBody = useMemo(() => hideComments(parsed.body), [parsed.body]);
  const { resolved: markdown, assets } = useResolvedWikilinks(
    vaultId,
    visibleBody,
    relativePath,
  );
  const headingIdsBySourceLine = useMemo(
    () =>
      new Map(
        extractMarkdownHeadings(visibleBody).map(({ sourceLine, id }) => [
          sourceLine,
          id,
        ]),
      ),
    [visibleBody],
  );
  const components = useMemo(
    () =>
      createNoteMarkdownComponents(
        vaultId,
        relativePath,
        headingIdsBySourceLine,
      ),
    [vaultId, relativePath, headingIdsBySourceLine],
  );

  const embedScope = useMemo(
    () =>
      slug === undefined ? null : { vaultId, chain: [slug], revision: null },
    [vaultId, slug],
  );

  return (
    <div className="note-editor-preview note-body">
      <NoteProperties
        properties={parsed.properties}
        vaultName={vaultName}
        collapsed={false}
        onToggleCollapsed={() => {}}
        onTagSelect={() => {}}
      />
      <NoteEmbedContext.Provider value={embedScope}>
        <ResolvedAssetsContext.Provider value={assets}>
          <ReactMarkdown
            urlTransform={noteUrlTransform}
            remarkPlugins={PREVIEW_REMARK_PLUGINS}
            rehypePlugins={PREVIEW_REHYPE_PLUGINS}
            components={components}
          >
            {markdown}
          </ReactMarkdown>
        </ResolvedAssetsContext.Provider>
      </NoteEmbedContext.Provider>
    </div>
  );
}
