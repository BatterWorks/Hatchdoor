// The Vault files a note's Markdown names, as the note page draws them: a link
// to a PDF or a canvas, and a picture or an embedded PDF.

import { useContext, type ReactNode } from "react";

import type { VaultId } from "../../types";
import { isCanvasHref, isPdfHref } from "./markdownLinks";
import { PdfPreview } from "./PdfPreview";
import { flattenText } from "./text";
import { markdownAssetHref, ResolvedAssetsContext } from "./wikilinks";

/** A link to a file the note names by its path: a PDF opens in a new tab, and a
 * canvas is a download (ADR-53). */
export function FileLink({
  vaultId,
  href,
  notePath,
  children,
}: {
  vaultId: VaultId;
  href: string;
  notePath: string;
  children?: ReactNode;
}) {
  const assets = useContext(ResolvedAssetsContext);
  const source = markdownAssetHref(vaultId, href, notePath, (path) =>
    assets.get(path),
  );
  if (!isPdfHref(href)) {
    return <a href={source}>{children}</a>;
  }
  const label = flattenText(children).trim() || "PDF";
  return (
    <a
      className="pdf-link"
      href={source}
      target="_blank"
      rel="noopener noreferrer"
      aria-label={`${label} (PDF document, opens in a new tab)`}
    >
      {children}
      <span className="pdf-link-badge" aria-hidden="true">
        PDF
      </span>
      <span className="pdf-link-open" aria-hidden="true">
        ↗
      </span>
    </a>
  );
}

export function NoteImage({
  vaultId,
  src,
  alt,
  notePath,
}: {
  vaultId: VaultId;
  src?: string;
  alt?: string;
  notePath: string;
}) {
  const assets = useContext(ResolvedAssetsContext);
  const source =
    typeof src === "string"
      ? markdownAssetHref(vaultId, src, notePath, (path) => assets.get(path))
      : src;
  if (typeof src === "string" && isCanvasHref(src)) {
    return (
      <FileLink vaultId={vaultId} href={src} notePath={notePath}>
        {alt || "Canvas"}
      </FileLink>
    );
  }
  if (typeof source === "string" && isPdfHref(source)) {
    return <PdfPreview src={source} label={alt ?? "PDF"} />;
  }
  return <img src={source} alt={alt ?? ""} loading="lazy" decoding="async" />;
}
