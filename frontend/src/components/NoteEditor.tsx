import {
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type DragEvent,
  type FormEvent,
  type KeyboardEvent,
  type ReactNode,
} from "react";

import { fetchAttachmentMaxBytes } from "../api/writeApi";
import type { ExplorerNote } from "../types";
import {
  applyWikilinkSelection,
  getWikilinkTrigger,
  matchNoteCandidates,
  type WikilinkTrigger,
} from "./note-page/autocomplete";
import { attachmentRejectionAtCurrentLimit } from "./note-page/attachmentDrop";
import { diffConflictLines } from "./note-page/conflictDiff";
import {
  buildContentWithFrontmatter,
  parseFrontmatterEntries,
  splitFrontmatter,
  type FrontmatterEntry,
} from "./note-page/frontmatter";
import { ShortcutKeys, UiButton } from "./ui";

type NoteEditorProps = {
  content: string;
  saving: boolean;
  /** The text differs from the note on disk. Said beside Save, because the
   * editor showed nothing between typing and saving (#844). */
  unsaved?: boolean;
  error: string | null;
  notice?: string | null;
  canReload?: boolean;
  noteCandidates?: ExplorerNote[];
  conflictReview?: {
    diskContent: string;
    draftContent: string;
    onUseDisk: () => void;
    onKeepDraft: () => void;
  } | null;
  /** Uploads the file and answers with where it landed, for the notice, and
   * the embed to insert, already in the Vault's link style. */
  onUploadAttachment?: (file: File) => Promise<UploadedAttachment>;
  /** The link autocomplete inserts for a chosen note, in the Vault's link
   * style. Absent means `[[title]]`. */
  formatNoteLink?: (note: ExplorerNote) => string;
  /** A demo_read_only refusal on an attachment upload takes over entirely
   * (#152): the app's own sentence lands in the shared notice strip instead
   * of this editor's own inline attachment notice. Returns whether the
   * error was a demo refusal. */
  onDemoRefusal?: (error: unknown) => boolean;
  onChange: (nextContent: string) => void;
  onSave: () => void | Promise<void>;
  onCancel: () => void;
  onReload?: () => void | Promise<void>;
  renderPreview?: (content: string) => ReactNode;
};

export type UploadedAttachment = { path: string; embed: string };

type AttachmentNotice = {
  tone: "loading" | "success" | "error";
  message: string;
};

export function NoteEditor({
  content,
  saving,
  unsaved = false,
  error,
  notice,
  canReload,
  noteCandidates = [],
  conflictReview,
  onUploadAttachment,
  formatNoteLink,
  onDemoRefusal,
  onChange,
  onSave,
  onCancel,
  onReload,
  renderPreview,
}: NoteEditorProps) {
  const textareaId = useId();
  const listboxId = useId();
  const [preview, setPreview] = useState(false);
  const [trigger, setTrigger] = useState<WikilinkTrigger | null>(null);
  const [attachmentNotice, setAttachmentNotice] =
    useState<AttachmentNotice | null>(null);
  const [dragActive, setDragActive] = useState(false);
  const [acIndex, setAcIndex] = useState(0);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const pendingCaretRef = useRef<number | null>(null);
  const lastQueryRef = useRef<string | null>(null);
  const frontmatter = useMemo(() => splitFrontmatter(content), [content]);
  const frontmatterFields = useMemo(
    () =>
      frontmatter.raw === null
        ? { editable: false, entries: [] as FrontmatterEntry[] }
        : parseFrontmatterEntries(frontmatter.raw),
    [frontmatter.raw],
  );
  const showFrontmatterFields =
    frontmatter.raw !== null &&
    frontmatterFields.editable &&
    frontmatterFields.entries.length > 0;
  const editorBody = showFrontmatterFields ? frontmatter.body : content;

  const acItems =
    trigger && noteCandidates.length > 0
      ? matchNoteCandidates(noteCandidates, trigger.query)
      : [];
  const showAutocomplete = !preview && trigger !== null && acItems.length > 0;

  // Opening Source is asking to type, so the caret starts in the text; it
  // stayed on the page and the first keys went nowhere (#844). Not on a touch
  // screen, where focus raises the keyboard over the note before it is read.
  useEffect(() => {
    if (window.matchMedia?.("(pointer: coarse)")?.matches) {
      return;
    }
    textareaRef.current?.focus({ preventScroll: true });
  }, []);

  // Restore the caret after a controlled update from selecting a suggestion.
  useEffect(() => {
    if (pendingCaretRef.current !== null && textareaRef.current) {
      const caret = pendingCaretRef.current;
      const textarea = textareaRef.current;
      textarea.focus();
      textarea.setSelectionRange(caret, caret);
      pendingCaretRef.current = null;
    }
  }, [content]);

  const syncTrigger = (value: string, caret: number) => {
    const next = getWikilinkTrigger(value, caret);
    setTrigger(next);
    const nextQuery = next?.query ?? null;
    if (nextQuery !== lastQueryRef.current) {
      setAcIndex(0);
      lastQueryRef.current = nextQuery;
    }
  };

  const selectCandidate = (note: ExplorerNote) => {
    const textarea = textareaRef.current;
    if (!textarea || !trigger) {
      return;
    }
    const result = applyWikilinkSelection(
      textarea.value,
      textarea.selectionStart,
      trigger.start,
      note.title,
      formatNoteLink?.(note),
    );
    pendingCaretRef.current = result.caret;
    updateContentBody(result.text);
    setTrigger(null);
    lastQueryRef.current = null;
  };

  const updateContentBody = (nextBody: string) => {
    if (showFrontmatterFields) {
      onChange(
        buildContentWithFrontmatter(
          frontmatterFields.entries,
          nextBody,
          content.startsWith("\uFEFF"),
        ),
      );
    } else {
      onChange(nextBody);
    }
  };

  // An upload ends renders after it began: its embed goes under the properties
  // as they are by then, not over them as they were (#1000).
  const updateContentBodyRef = useRef(updateContentBody);
  updateContentBodyRef.current = updateContentBody;

  const updateFrontmatterField = (id: string, value: string) => {
    const nextEntries = frontmatterFields.entries.map((entry) =>
      entry.id === id ? { ...entry, value } : entry,
    );
    onChange(
      buildContentWithFrontmatter(
        nextEntries,
        frontmatter.body,
        content.startsWith("\uFEFF"),
      ),
    );
  };

  const insertAttachmentAtCaret = (
    { path, embed }: UploadedAttachment,
    textarea: HTMLTextAreaElement,
  ) => {
    const start = textarea.selectionStart;
    const end = textarea.selectionEnd;
    const nextBody =
      textarea.value.slice(0, start) + embed + textarea.value.slice(end);
    pendingCaretRef.current = start + embed.length;
    updateContentBodyRef.current(nextBody);
    setAttachmentNotice({
      tone: "success",
      message: `Inserted attachment: ${path}`,
    });
  };

  const uploadEditorFile = async (
    file: File,
    textarea: HTMLTextAreaElement,
  ) => {
    if (!onUploadAttachment) {
      return;
    }
    const rejection = await attachmentRejectionAtCurrentLimit(
      file,
      fetchAttachmentMaxBytes,
    );
    if (rejection) {
      setAttachmentNotice({ tone: "error", message: rejection });
      return;
    }
    setAttachmentNotice({
      tone: "loading",
      message: "Uploading attachment...",
    });
    try {
      insertAttachmentAtCaret(await onUploadAttachment(file), textarea);
    } catch (error) {
      if (onDemoRefusal?.(error)) {
        setAttachmentNotice(null);
        return;
      }
      const message = error instanceof Error ? error.message : "Upload failed.";
      setAttachmentNotice({ tone: "error", message });
    }
  };

  // Any file is a candidate; attachmentRejectionAtCurrentLimit decides, so an unsupported
  // drop gets a message rather than being silently ignored.
  const firstAttachmentFile = (files: FileList | File[]) =>
    Array.from(files)[0];

  const firstClipboardAttachmentFile = (clipboardData: DataTransfer) => {
    const file = firstAttachmentFile(clipboardData.files);
    if (file) {
      return file;
    }
    return Array.from(clipboardData.items)
      .filter((item) => item.kind === "file")
      .map((item) => item.getAsFile())
      .find((item): item is File => item !== null);
  };

  const handlePaste = (event: ClipboardEvent<HTMLTextAreaElement>) => {
    if (!onUploadAttachment) {
      return;
    }
    const file = firstClipboardAttachmentFile(event.clipboardData);
    if (!file) {
      return;
    }
    event.preventDefault();
    void uploadEditorFile(file, event.currentTarget);
  };

  const handleDrop = (event: DragEvent<HTMLTextAreaElement>) => {
    if (!onUploadAttachment) {
      return;
    }
    const file = firstAttachmentFile(event.dataTransfer.files);
    if (!file) {
      return;
    }
    event.preventDefault();
    setDragActive(false);
    void uploadEditorFile(file, event.currentTarget);
  };

  const handleDragEnter = (event: DragEvent<HTMLTextAreaElement>) => {
    if (onUploadAttachment && firstAttachmentFile(event.dataTransfer.files)) {
      event.preventDefault();
      setDragActive(true);
    }
  };

  const handleDragLeave = () => {
    setDragActive(false);
  };

  const handleSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    void onSave();
  };

  const handleFormKeyDown = (event: KeyboardEvent<HTMLFormElement>) => {
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
      event.preventDefault();
      if (!saving) {
        void onSave();
      }
    }
  };

  const handleTextareaKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (!showAutocomplete) {
      return;
    }
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setAcIndex((i) => (i + 1) % acItems.length);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setAcIndex((i) => (i - 1 + acItems.length) % acItems.length);
    } else if (event.key === "Enter" || event.key === "Tab") {
      event.preventDefault();
      selectCandidate(acItems[Math.min(acIndex, acItems.length - 1)]);
    } else if (event.key === "Escape") {
      event.preventDefault();
      setTrigger(null);
    }
  };

  return (
    <form
      className="note-editor"
      onSubmit={handleSubmit}
      onKeyDown={handleFormKeyDown}
    >
      <div className="note-editor-header">
        <label htmlFor={textareaId}>Markdown content</label>
        {renderPreview ? (
          <div
            className="note-editor-modes"
            role="tablist"
            aria-label="Editor mode"
          >
            <UiButton
              type="button"
              className="close-note"
              role="tab"
              aria-selected={!preview}
              onClick={() => setPreview(false)}
            >
              Write
            </UiButton>
            <UiButton
              type="button"
              className="close-note"
              role="tab"
              aria-selected={preview}
              onClick={() => setPreview(true)}
            >
              Preview
            </UiButton>
          </div>
        ) : null}
      </div>
      {error ? (
        <p className="note-editor-error" role="alert">
          {error}
        </p>
      ) : null}
      {notice && !conflictReview ? (
        <p className="note-editor-notice" role="status">
          {notice}
        </p>
      ) : null}
      {attachmentNotice && !conflictReview ? (
        <AttachmentNotice notice={attachmentNotice} />
      ) : null}
      {conflictReview ? (
        <ConflictReviewPanel conflictReview={conflictReview} saving={saving} />
      ) : null}
      {preview && renderPreview ? (
        renderPreview(content)
      ) : (
        <div
          className={
            dragActive ? "note-editor-input drag-active" : "note-editor-input"
          }
        >
          {showFrontmatterFields ? (
            <FrontmatterFields
              entries={frontmatterFields.entries}
              saving={saving}
              onFieldChange={updateFrontmatterField}
            />
          ) : null}
          <textarea
            id={textareaId}
            ref={textareaRef}
            className="note-editor-textarea"
            dir="auto"
            value={editorBody}
            disabled={saving}
            aria-expanded={showAutocomplete}
            aria-controls={listboxId}
            aria-autocomplete="list"
            onChange={(event) => {
              updateContentBody(event.target.value);
              syncTrigger(event.target.value, event.target.selectionStart);
            }}
            onClick={(event) =>
              syncTrigger(
                event.currentTarget.value,
                event.currentTarget.selectionStart,
              )
            }
            onPaste={handlePaste}
            onDragOver={(event) => {
              if (onUploadAttachment) {
                event.preventDefault();
              }
            }}
            onDragEnter={handleDragEnter}
            onDragLeave={handleDragLeave}
            onDrop={handleDrop}
            onKeyDown={handleTextareaKeyDown}
          />
          {dragActive ? (
            <div className="note-editor-drop-target" aria-hidden="true">
              Drop an image or PDF to attach
            </div>
          ) : null}
          {showAutocomplete ? (
            <AutocompleteList
              id={listboxId}
              items={acItems}
              activeIndex={acIndex}
              onSelect={selectCandidate}
            />
          ) : null}
        </div>
      )}
      <div className="note-editor-toolbar">
        {/* Lit once there is something to save, so Save and Cancel no longer
            look alike at the moment the choice matters (#844). */}
        <UiButton
          className={unsaved ? "close-note is-primary" : "close-note"}
          type="submit"
          disabled={saving}
        >
          {saving ? "Saving..." : "Save"}
        </UiButton>
        {canReload && onReload ? (
          <UiButton
            className="close-note"
            type="button"
            onClick={() => void onReload()}
            disabled={saving}
          >
            Reload latest
          </UiButton>
        ) : null}
        <UiButton
          className="close-note"
          type="button"
          onClick={onCancel}
          disabled={saving}
        >
          Cancel
        </UiButton>
        {/* After the buttons, so they do not move when it appears (#844). */}
        {unsaved && !saving ? (
          <span className="save-state note-editor-unsaved">Unsaved</span>
        ) : null}
        <span className="note-editor-hint" aria-hidden="true">
          <ShortcutKeys keys="S" /> to save · [[ to link
        </span>
      </div>
    </form>
  );
}

function AttachmentNotice({ notice }: { notice: AttachmentNotice }) {
  return (
    <p className={`note-editor-notice attachment-${notice.tone}`} role="status">
      {notice.message}
    </p>
  );
}

function FrontmatterFields({
  entries,
  saving,
  onFieldChange,
}: {
  entries: FrontmatterEntry[];
  saving: boolean;
  onFieldChange: (id: string, value: string) => void;
}) {
  return (
    <div className="note-editor-properties" aria-label="Frontmatter properties">
      {entries.map((entry) => (
        <FrontmatterField
          key={entry.id}
          entry={entry}
          saving={saving}
          onFieldChange={onFieldChange}
        />
      ))}
    </div>
  );
}

/**
 * The field shows what was typed while it has focus. Its value otherwise
 * comes back from the rebuilt note, which cannot hold a list's trailing
 * comma, so the comma that starts a new item would vanish as it is typed
 * (#817).
 */
function FrontmatterField({
  entry,
  saving,
  onFieldChange,
}: {
  entry: FrontmatterEntry;
  saving: boolean;
  onFieldChange: (id: string, value: string) => void;
}) {
  const [typed, setTyped] = useState<string | null>(null);

  return (
    <label className="note-editor-property">
      <span className="note-editor-property-label">{entry.key}</span>
      <input
        type="text"
        value={typed ?? entry.value}
        aria-label={`Property ${entry.key}`}
        disabled={saving}
        onFocus={() => setTyped(entry.value)}
        onBlur={() => setTyped(null)}
        onChange={(event) => {
          setTyped(event.target.value);
          onFieldChange(entry.id, event.target.value);
        }}
      />
    </label>
  );
}

function ConflictReviewPanel({
  conflictReview,
  saving,
}: {
  conflictReview: NonNullable<NoteEditorProps["conflictReview"]>;
  saving: boolean;
}) {
  return (
    <section className="note-editor-conflict" aria-label="Conflict review">
      <div className="note-editor-conflict-header">
        <div>
          <h3>Conflict review</h3>
          <p>Compare the latest disk version with your draft before saving.</p>
        </div>
        <div className="note-editor-conflict-actions">
          <UiButton
            className="close-note note-editor-conflict-secondary"
            type="button"
            onClick={conflictReview.onUseDisk}
            disabled={saving}
          >
            Discard draft and use disk
          </UiButton>
          <UiButton
            className="close-note note-editor-conflict-primary"
            type="button"
            onClick={conflictReview.onKeepDraft}
            disabled={saving}
          >
            Keep draft on latest
          </UiButton>
        </div>
      </div>
      <div className="note-editor-conflict-diff">
        {diffConflictLines(
          conflictReview.diskContent,
          conflictReview.draftContent,
        ).map((line, index) =>
          line.kind === "skip" ? (
            <div
              // Diff rows can repeat, so the index is the stable row identity.
              key={index}
              className="note-editor-conflict-line skip"
            >
              <span className="note-editor-conflict-marker">…</span>
              <span className="note-editor-conflict-marker">
                {line.count === 1
                  ? "1 unchanged line"
                  : `${line.count} unchanged lines`}
              </span>
            </div>
          ) : (
            <div
              key={index}
              className={`note-editor-conflict-line ${line.kind}`}
            >
              <span className="note-editor-conflict-marker">{line.kind}</span>
              <code>{line.text}</code>
            </div>
          ),
        )}
      </div>
    </section>
  );
}

function AutocompleteList({
  id,
  items,
  activeIndex,
  onSelect,
}: {
  id: string;
  items: ExplorerNote[];
  activeIndex: number;
  onSelect: (note: ExplorerNote) => void;
}) {
  return (
    <ul
      id={id}
      className="note-editor-autocomplete"
      role="listbox"
      aria-label="Link suggestions"
    >
      {items.map((note, index) => (
        <li key={`${note.vault_id}:${note.slug}`} role="presentation">
          <button
            type="button"
            role="option"
            aria-selected={index === activeIndex}
            className={
              index === activeIndex
                ? "note-editor-autocomplete-item active"
                : "note-editor-autocomplete-item"
            }
            // Keep the textarea selection while clicking.
            onMouseDown={(event) => {
              event.preventDefault();
              onSelect(note);
            }}
          >
            {note.title}
          </button>
        </li>
      ))}
    </ul>
  );
}
