import { useContext, type ReactNode } from "react";

import { decodeLinkPath, noteLinkTarget } from "./markdownLinks";
import {
  MissingLinkContext,
  newNoteFromLink,
  type NoteLinkRef,
} from "./missingLinks";
import { flattenText } from "./text";

/**
 * A link to a note that does not exist. Where a note can be created it is a
 * button that opens the New note dialog (#851); anywhere else, and for a link
 * that names a file, it is marked and does nothing.
 */
export function MissingLink({
  link,
  notePath,
  children,
}: {
  link: NoteLinkRef;
  /** The note the link is written in, which for an embed is not the page's. */
  notePath: string;
  children?: ReactNode;
}) {
  const open = useContext(MissingLinkContext);
  const title = `Missing: ${missingName(link)}`;
  if (!open || !newNoteFromLink(link, notePath, [])) {
    return (
      <span className="broken-link" title={title}>
        {children}
      </span>
    );
  }
  // A span, not a `<button>`: a button is laid out as one box, so a long link
  // could not wrap with the sentence around it.
  return (
    <span
      className="broken-link can-create"
      role="button"
      tabIndex={0}
      title={title}
      aria-label={`${flattenText(children).trim() || missingName(link)}, this note does not exist yet, create it`}
      onClick={(event) => {
        // Inside a folded callout's title the click would also fold it.
        event.preventDefault();
        open(link, notePath);
      }}
      onKeyDown={(event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          open(link, notePath);
        }
      }}
    >
      {children}
    </span>
  );
}

function missingName(link: NoteLinkRef): string {
  return link.form === "markdown"
    ? decodeLinkPath(noteLinkTarget(link.target)?.rawPath ?? link.target)
    : link.target;
}
