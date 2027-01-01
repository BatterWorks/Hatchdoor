import {
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { revealHeadingRow } from "./dom";
import { Link } from "react-router-dom";

import { normalizeTags, type FrontmatterValue } from "../../lib/markdown";
import { detectLineEnding } from "../../lib/sourceMap";
import type { NoteHeading } from "../../lib/noteHeadings";
import type { NoteLinks } from "../../types";
import { UiButton } from "../ui";
import {
  buildContentWithFrontmatter,
  parseFrontmatterEntries,
  splitFrontmatter,
} from "./frontmatter";

export function NoteProperties({
  properties,
  vaultName,
  content,
  editable = false,
  collapsed,
  onToggleCollapsed,
  onTagSelect,
  onChange,
  onFieldOpen,
  actions,
}: {
  properties: Record<string, FrontmatterValue>;
  /** The open note's own Vault, shown as a leading synthetic row (#140).
   * Passed only when more than one Vault is enabled; absent otherwise, so a
   * single-Vault instance keeps today's grid unchanged. */
  vaultName?: string;
  /** The whole note, needed to rewrite the frontmatter in place. */
  content?: string;
  editable?: boolean;
  collapsed: boolean;
  onToggleCollapsed: () => void;
  onTagSelect: (tag: string) => void;
  /** `fieldOpen`: the value is handed over because the page may be closing,
   * and the reader has not left the field. */
  onChange?: (next: string, fieldOpen: boolean) => void;
  /** Told when a property's field opens, with a function that hands over what
   * is typed in it, and `null` once it has closed. The page calls that function
   * when it may be closing. */
  onFieldOpen?: (handOver: (() => void) | null) => void;
  /** The page's own controls (save state, Edit), shown at the end of this
   * section's heading line. */
  actions?: ReactNode;
}) {
  const [editingKey, setEditingKey] = useState<string | null>(null);

  // A value handed over is in `content` already but may not have been sent.
  const handedOverRef = useRef(false);
  const writeProperty = (key: string, value: string, fieldOpen: boolean) => {
    if (!content || !onChange) {
      return;
    }
    const { raw, body } = splitFrontmatter(content);
    if (raw === null) {
      return;
    }
    const parsed = parseFrontmatterEntries(raw);
    if (!parsed.editable) {
      return;
    }
    const next = parsed.entries.map((entry) =>
      entry.key === key ? { ...entry, value } : entry,
    );
    // buildContentWithFrontmatter joins with LF, so a CRLF note would come
    // back entirely rewritten: a whole-file diff from editing one property.
    const rebuilt = buildContentWithFrontmatter(
      next,
      body,
      content.startsWith("\uFEFF"),
    );
    const ending = detectLineEnding(content);
    const nextContent =
      ending === "\n" ? rebuilt : rebuilt.split("\n").join("\r\n");
    // Opening a value and leaving it is not an edit: writing it anyway would
    // save, and commit, a note nobody changed (#817).
    if (nextContent !== content || (handedOverRef.current && !fieldOpen)) {
      handedOverRef.current = fieldOpen;
      onChange(nextContent, fieldOpen);
    }
  };

  const canEdit = editable && !!content && !!onChange;
  const entries = Object.entries(properties);
  const hasRows = entries.length > 0 || !!vaultName;
  if (!hasRows && !actions) {
    return null;
  }

  return (
    <section className="note-properties" data-collapsed={collapsed}>
      {/*
       * The heading is the disclosure, which is what removed the separate
       * Show/Hide button. Button-inside-heading rather than heading-inside-
       * button: a heading is flow content and is not valid inside a button,
       * and this way the outline keeps its "Properties" entry.
       *
       * The caret is the same affordance as the sidebar folder rows, so a
       * collapsible thing reads the same way wherever it appears.
       *
       * The page's own actions ride on this line rather than beside the title:
       * up there they took width from it, and a long title wrapped around
       * them. This line already runs the full measure and has room to spare.
       */}
      <div className="note-properties-head">
        {hasRows ? (
          <h3 className="note-properties-head-title">
            <button
              type="button"
              className="note-properties-toggle"
              data-open={!collapsed}
              onClick={onToggleCollapsed}
              aria-expanded={!collapsed}
              aria-controls="note-properties-grid"
            >
              <span className="note-properties-caret" aria-hidden="true" />
              Properties
            </button>
          </h3>
        ) : (
          // Nothing to disclose, but the actions still need their line — and a
          // dead "Properties" toggle that opens on to nothing is worse than no
          // label at all.
          <span className="note-properties-head-title" />
        )}
        {actions ? (
          <div className="note-properties-actions">{actions}</div>
        ) : null}
      </div>

      {/* Rendered even when collapsed, and hidden: `aria-controls` pointing at
          an element that does not exist is worse than a hidden one. */}
      <dl
        id="note-properties-grid"
        className="note-properties-grid"
        hidden={collapsed || !hasRows}
      >
        {vaultName ? (
          <div className="note-property-row">
            <dt>Vault</dt>
            <dd>{vaultName}</dd>
          </div>
        ) : null}
        {entries.map(([key, value]) => (
          <div key={key} className="note-property-row">
            <dt>{key}</dt>
            <dd>
              {editingKey === key ? (
                <PropertyInput
                  initialValue={
                    Array.isArray(value) ? value.join(", ") : String(value)
                  }
                  propertyName={key}
                  onCommit={(next) => {
                    setEditingKey(null);
                    writeProperty(key, next, false);
                  }}
                  onFieldOpen={onFieldOpen}
                  onHandOver={(next) => writeProperty(key, next, true)}
                />
              ) : (
                <span
                  className={canEdit ? "note-property-value" : undefined}
                  onClick={canEdit ? () => setEditingKey(key) : undefined}
                >
                  {key === "tags" ? (
                    <TagChips
                      tags={normalizeTags(value)}
                      onSelect={
                        canEdit ? () => setEditingKey(key) : onTagSelect
                      }
                    />
                  ) : (
                    <PropertyValue value={value} />
                  )}
                </span>
              )}
            </dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

/**
 * Frontmatter values edit in place for the same reason blocks do: changing a
 * tag should not require dropping the whole note into source mode.
 *
 * The typed value lives here alone, so it is handed over whenever this field
 * can go away without the reader leaving it (#974): React reports no blur for
 * a field it removes, as it does on Back, and none comes when the tab closes.
 */
function PropertyInput({
  initialValue,
  propertyName,
  onCommit,
  onHandOver,
  onFieldOpen,
}: {
  initialValue: string;
  propertyName: string;
  /** The reader is done with the field. */
  onCommit: (value: string) => void;
  /** The page may be closing with the field still open. */
  onHandOver: (value: string) => void;
  onFieldOpen?: (handOver: (() => void) | null) => void;
}) {
  const [value, setValue] = useState(initialValue);
  const ref = useRef<HTMLInputElement | null>(null);
  // The last value the page was given, and whether only in passing.
  const givenRef = useRef(initialValue);
  const inPassingRef = useRef(false);
  const latestRef = useRef({ value, onCommit, onHandOver });
  latestRef.current = { value, onCommit, onHandOver };
  const commit = () => {
    givenRef.current = value;
    inPassingRef.current = false;
    onCommit(value);
  };

  useLayoutEffect(() => {
    ref.current?.focus();
    ref.current?.select();
  }, []);

  // A layout effect, so that it runs in the commit that removes the field,
  // while the page still saves for the note being left.
  useLayoutEffect(
    () => () => {
      const { value, onCommit } = latestRef.current;
      if (value !== givenRef.current || inPassingRef.current) {
        onCommit(value);
      }
    },
    [],
  );

  useLayoutEffect(() => {
    if (!onFieldOpen) {
      return;
    }
    onFieldOpen(() => {
      const { value, onHandOver } = latestRef.current;
      if (value !== givenRef.current) {
        givenRef.current = value;
        inPassingRef.current = true;
        onHandOver(value);
      }
    });
    return () => onFieldOpen(null);
  }, [onFieldOpen]);

  return (
    <input
      ref={ref}
      className="field-input note-property-input"
      aria-label={`Editing ${propertyName}`}
      value={value}
      onChange={(event) => setValue(event.target.value)}
      onBlur={commit}
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing) {
          return;
        }
        if (event.key === "Enter" || event.key === "Escape") {
          event.preventDefault();
          commit();
        }
      }}
    />
  );
}

function PropertyValue({ value }: { value: FrontmatterValue }) {
  if (Array.isArray(value)) {
    return <span>{value.join(", ")}</span>;
  }
  return <span>{value}</span>;
}

function TagChips({
  tags,
  onSelect,
}: {
  tags: string[];
  onSelect: (tag: string) => void;
}) {
  if (tags.length === 0) {
    return <span>None</span>;
  }

  return (
    <div className="tag-chip-list">
      {tags.map((tag) => (
        <button
          type="button"
          key={tag}
          className="tag-chip"
          onClick={() => onSelect(tag)}
          title={`Search tag: ${tag}`}
        >
          #{tag}
        </button>
      ))}
    </div>
  );
}

export function SearchHitNavigator({
  totalHits,
  activeHit,
  onSelect,
  onClose,
}: {
  totalHits: number;
  activeHit: number;
  onSelect: (index: number) => void;
  /** Stops marking the matches. The bar and its marks used to stay for as
   * long as the note was open (#844). */
  onClose?: () => void;
}) {
  if (totalHits <= 0) {
    return null;
  }

  const canNavigate = totalHits > 1;
  const previous = () => {
    if (!canNavigate) {
      return;
    }
    onSelect((activeHit - 1 + totalHits) % totalHits);
  };
  const next = () => {
    if (!canNavigate) {
      return;
    }
    onSelect((activeHit + 1) % totalHits);
  };

  return (
    <div className="note-search-nav" aria-label="Search matches in note">
      <span>
        Match {Math.min(activeHit + 1, totalHits)} of {totalHits}
      </span>
      <div className="note-search-nav-actions">
        <UiButton
          className="close-note"
          onClick={previous}
          disabled={!canNavigate}
        >
          Prev
        </UiButton>
        <UiButton className="close-note" onClick={next} disabled={!canNavigate}>
          Next
        </UiButton>
        {onClose ? (
          <UiButton
            className="close-note"
            onClick={onClose}
            aria-label="Stop showing the search matches"
          >
            Done
          </UiButton>
        ) : null}
      </div>
    </div>
  );
}

export function NoteLinksPanel({
  vaultId,
  links,
}: {
  vaultId: string;
  links: NoteLinks | null;
}) {
  const outgoing = links?.outgoing ?? [];
  const backlinks = links?.backlinks ?? [];
  if (outgoing.length === 0 && backlinks.length === 0) {
    return null;
  }
  const totalLinks = outgoing.length + backlinks.length;

  return (
    <details className="note-links-panel" aria-label="Note links">
      <summary>
        <span className="note-links-label">Links</span>
        <span className="note-links-rule" aria-hidden="true" />
        <span className="note-links-count">
          {String(totalLinks).padStart(2, "0")}
        </span>
      </summary>
      <div className="note-links-body">
        <div className="note-links-grid">
          <NoteLinksList vaultId={vaultId} title="Outgoing" links={outgoing} />
          <NoteLinksList
            vaultId={vaultId}
            title="Backlinks"
            links={backlinks}
          />
        </div>
      </div>
    </details>
  );
}

function NoteLinksList({
  vaultId,
  title,
  links,
}: {
  vaultId: string;
  title: string;
  links: NoteLinks["outgoing"];
}) {
  return (
    <section className="note-links-list">
      <h4>{title}</h4>
      {links.length === 0 ? (
        <p className="note-links-empty">None</p>
      ) : (
        <ul>
          {links.map((link) => (
            <li key={`${title}-${link.slug}`}>
              <Link
                to={`/v/${encodeURIComponent(vaultId)}/n/${link.slug}`}
                title={`${link.relative_path}.md`}
              >
                {link.title}
              </Link>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

export function NoteTocDesktop({
  headings,
  current,
  onJump,
}: {
  headings: NoteHeading[];
  current?: number;
  onJump: (id: string) => void;
}) {
  if (headings.length === 0) {
    return null;
  }

  return (
    <nav className="note-toc note-toc-desktop" aria-label="Table of contents">
      <p className="note-toc-title">On this page</p>
      <ul>
        {headings.map((heading) => (
          <li key={heading.sourceLine}>
            <button
              type="button"
              className="note-toc-link"
              ref={
                current === heading.sourceLine ? revealHeadingRow : undefined
              }
              aria-current={
                current === heading.sourceLine ? "location" : undefined
              }
              data-level={heading.level}
              onClick={() => onJump(heading.id)}
            >
              {heading.text}
            </button>
          </li>
        ))}
      </ul>
    </nav>
  );
}

export function NoteTocMobile({
  headings,
  current,
  onJump,
}: {
  headings: NoteHeading[];
  current?: number;
  onJump: (id: string) => void;
}) {
  const detailsRef = useRef<HTMLDetailsElement>(null);

  if (headings.length === 0) {
    return null;
  }

  const jumpFromMobileToc = (id: string) => {
    detailsRef.current?.removeAttribute("open");
    onJump(id);
  };

  return (
    <details ref={detailsRef} className="note-toc note-toc-mobile">
      <summary>
        <span className="note-toc-mobile-label">On this page</span>
        <span className="note-toc-mobile-count">{headings.length}</span>
      </summary>
      <ul>
        {headings.map((heading) => (
          <li key={heading.sourceLine}>
            <button
              type="button"
              className="note-toc-link"
              aria-current={
                current === heading.sourceLine ? "location" : undefined
              }
              data-level={heading.level}
              onClick={() => jumpFromMobileToc(heading.id)}
            >
              {heading.text}
            </button>
          </li>
        ))}
      </ul>
    </details>
  );
}
