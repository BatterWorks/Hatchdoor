// One CodeMirror 6 editor over the whole note body, Obsidian Live Preview
// style (#540, #541). Markdown syntax shows on the caret line and renders
// everywhere else; the document is the file's text and nothing re-serializes
// it.
//
// The view is uncontrolled: it owns the text between commits and reports
// every change up. `value` is reconciled only when it differs from the
// document, which is how an undo, a conflict resolution or a reload reaches
// an open editor without resetting the caret on every keystroke.

import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
  type RefObject,
} from "react";

import { closeBrackets, closeBracketsKeymap } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { markdownKeymap, markdownLanguage } from "@codemirror/lang-markdown";
import { indentOnInput } from "@codemirror/language";
import { search, searchKeymap } from "@codemirror/search";
import {
  Compartment,
  EditorSelection,
  EditorState,
  Prec,
  Transaction,
} from "@codemirror/state";
import {
  drawSelection,
  dropCursor,
  EditorView,
  highlightActiveLine,
  highlightSpecialChars,
  keymap,
  placeholder,
  tooltips,
} from "@codemirror/view";
import {
  atomicEditorTheme,
  atomicMarkdownSyntax,
  autoCloseCodeFence,
  extendEmphasisPair,
  highlightMarkdown,
  inlinePreview,
  startAsteriskList,
} from "@atomic-editor/editor";
import "@atomic-editor/editor/styles.css";

import { fetchAttachmentMaxBytes } from "../../../api/writeApi";
import type { ExplorerNote } from "../../../types";
import type { UploadedAttachment } from "../../NoteEditor";
import { attachmentRejectionAtCurrentLimit } from "../attachmentDrop";
import { callouts } from "./callouts";
import { highlightColours } from "./highlightColours";
import { markKeymap } from "./commands";
import { focusTracking } from "./focusState";
import {
  assetsResolved,
  imageWidgets,
  isImageTarget,
  type ResolveAssetSrc,
} from "./imageWidgets";
import { indentedCode } from "./indentedCode";
import { KeyboardBar } from "./KeyboardBar";
import { linkDestination, noteLinkTarget } from "../markdownLinks";
import { noteMarkdown } from "./linkBrackets";
import type { NoteLinkRef } from "../missingLinks";
import { noteWikilinks } from "./noteWikilinks";
import { missingNoteLinks } from "./missingNoteLinks";
import { completionMenus, selectionToolbar } from "./menus";
import { isPdfTarget, renderedBlocks } from "./renderedBlocks";
import { paneOf, readPlace, returnToPlace, type EditorPlace } from "./place";
import { readingLook } from "./readingLook";
import { referenceLinks } from "./referenceLinks";
import { searchHighlight, searchHits, showSearch } from "./searchHighlight";
import { severalCarets } from "./severalCarets";
import { tables } from "./tableCaret";
import { tableCells } from "./tableCells";
import { tableLinks } from "./tableLinks";
import { tablePictures } from "./tablePictures";
import { tableReferences } from "./tableReferences";
import { centreTableHit, tableSearchHits } from "./tableSearchHits";
import { WidgetPortals } from "./WidgetPortals";
import { createPortalRegistry } from "./widgetPortals";
import { wikilinkSyntax } from "./wikilinkSyntax";

export type LiveEditorHandle = {
  focus: () => void;
  /** Leaves the editor, which commits whatever was typed. */
  blur: () => void;
  /** Scroll a 1-based body line to the top of the pane. */
  scrollToLine: (line: number) => void;
  /** The 1-based body line at the top of the pane, or null before the
   * editor exists. */
  topLine: (edge?: "exact") => number | null;
  /** Centre the n-th search hit, and whether there is one. `currentHit` is
   * what marks it. */
  scrollToHit: (index: number) => boolean;
  /** Where the reader is, by the note's text (#855). */
  place: () => EditorPlace | null;
  /** Back to a place. Cheap when already there, so it can be asked again
   * while pictures and diagrams settle. */
  returnTo: (place: EditorPlace) => void;
};

export type LiveEditorProps = {
  /** The note body with `\n` line endings. */
  value: string;
  /** The `?q=` query to mark; empty for none. */
  searchQuery: string;
  /** Which match the reader is on, counted from 0. */
  currentHit?: number;
  /** Coarse pointer: keyboard bar instead of the floating toolbar. */
  touch: boolean;
  noteCandidates: ExplorerNote[];
  /** The link text `[[` completion writes for a chosen note (ADR-33). */
  formatNoteLink: (note: ExplorerNote) => string;
  /** A link to a note, when it is clicked. */
  onOpenNote: (link: NoteLinkRef) => void;
  /**
   * Where a wikilink points, for the resolved/missing styling; null when
   * unknown. Asked once per target as links come into view, so it may go to
   * the server (#544).
   */
  resolveNote: (
    target: string,
  ) => Promise<{ label: string; missing: boolean } | null>;
  /**
   * Whether the server has said that no note answers to a link (#851). Asked
   * of the forms the wikilink extension does not resolve, and asked again
   * with `assetsResolvedFor`.
   */
  isMissingNote?: (link: NoteLinkRef) => boolean;
  /** An attachment path as written, turned into something the browser can load. */
  resolveAssetSrc: ResolveAssetSrc;
  /**
   * The body the page's link and asset resolution has settled for. Each
   * change draws every embed again through `resolveAssetSrc`, and every
   * missing link through `isMissingNote`, which by then know the server's
   * answers (#544).
   */
  assetsResolvedFor?: string;
  /** Goes up when the answers `resolveNote` gave may no longer hold (#851). */
  linksRevision?: number;
  /** Every change, for the idle flush and the draft. */
  onChange: (body: string) => void;
  /** Leaving the editor with changes: the document to save. */
  onCommit: (body: string) => void;
  onFocusChange?: (focused: boolean) => void;
  onSearchHits?: (count: number) => void;
  onUploadAttachment?: (file: File) => Promise<UploadedAttachment>;
  /** A rejected or failed upload, as a sentence for the notice strip. */
  onUploadNotice?: (message: string) => void;
  onUploadError?: (error: unknown) => void;
};

/** The wikilinks, asking the page for each link's note. */
function wikilinksOf(propsRef: RefObject<LiveEditorProps>) {
  return noteWikilinks({
    onOpen: (target) =>
      propsRef.current.onOpenNote({ form: "wikilink", target }),
    // An attachment embed is drawn by its own widget under the line; its
    // target is a file, not a note to resolve or open.
    isNote: (target) => !isImageTarget(target) && !isPdfTarget(target),
    resolve: (target) => propsRef.current.resolveNote(target),
  });
}

export const LiveEditor = forwardRef<LiveEditorHandle, LiveEditorProps>(
  function LiveEditor(props, ref) {
    const hostRef = useRef<HTMLDivElement | null>(null);
    const viewRef = useRef<EditorView | null>(null);
    const [focused, setFocused] = useState(false);
    // Handlers are rebuilt on every render of the page; the view is built
    // once. Reading them through a ref keeps the extensions bound to the
    // current ones without rebuilding the editor under the caret.
    const propsRef = useRef(props);
    propsRef.current = props;
    const committedRef = useRef(props.value);
    const applyingExternalRef = useRef(false);
    const wikilinksRef = useRef(new Compartment());
    // The rendered blocks draw the reading view's components into their
    // widgets through this registry (#544).
    const portalsRef = useRef(createPortalRegistry());
    const currentHit = props.currentHit ?? 0;

    const reportHits = useCallback((state: EditorState) => {
      propsRef.current.onSearchHits?.(searchHits(state).length);
    }, []);

    const insertAtCaret = useCallback(
      (view: EditorView, text: string, pos?: number) => {
        const at = pos ?? view.state.selection.main.head;
        const line = view.state.doc.lineAt(at);
        // An embed takes a line of its own, after whatever the caret sits in.
        const insert = line.length === 0 ? text : `\n${text}`;
        const from = line.length === 0 ? line.from : line.to;
        view.dispatch({
          changes: { from, insert },
          selection: { anchor: from + insert.length },
          userEvent: "input",
        });
      },
      [],
    );

    const uploadFile = useCallback(
      async (view: EditorView, file: File, pos?: number) => {
        const { onUploadAttachment, onUploadNotice, onUploadError } =
          propsRef.current;
        if (!onUploadAttachment) {
          return;
        }
        const rejection = await attachmentRejectionAtCurrentLimit(
          file,
          fetchAttachmentMaxBytes,
        );
        if (rejection) {
          onUploadNotice?.(rejection);
          return;
        }
        try {
          const { embed } = await onUploadAttachment(file);
          if (viewRef.current === view) {
            insertAtCaret(view, embed, pos);
          }
        } catch (error) {
          onUploadError?.(error);
        }
      },
      [insertAtCaret],
    );

    useEffect(() => {
      const host = hostRef.current;
      if (!host) {
        return;
      }
      const openWebAddress = (url: string) => {
        try {
          const target = new URL(url);
          if (["http:", "https:", "mailto:"].includes(target.protocol)) {
            window.open(url, "_blank", "noopener,noreferrer");
          }
        } catch {
          // Note content is untrusted: a relative target that names no note,
          // or a malformed one, opens nothing.
        }
      };
      const openDestination = (url: string) => {
        if (noteLinkTarget(url)) {
          propsRef.current.onOpenNote({ form: "markdown", target: url });
        } else {
          openWebAddress(url);
        }
      };
      const openWritten = (written: string) => {
        const url = linkDestination(written);
        // A bare `www.example.md` or `name@example.md` in the text is an
        // address, `.md` being a country's ending too, and comes here looking
        // just like the destination of `[x](name@example.md)`, which is a note.
        const bareAddress =
          /^(?:www\.|[^\s/@]+@)/i.test(url) &&
          !viewRef.current?.state.doc.toString().includes(`](${written}`);
        if (bareAddress) {
          openWebAddress(url);
        } else {
          openDestination(url);
        }
      };
      const view = new EditorView({
        parent: host,
        state: EditorState.create({
          doc: propsRef.current.value,
          extensions: [
            highlightSpecialChars(),
            history(),
            drawSelection(),
            dropCursor(),
            indentOnInput(),
            highlightActiveLine(),
            closeBrackets(),
            severalCarets,
            startAsteriskList,
            extendEmphasisPair,
            autoCloseCodeFence,
            EditorView.lineWrapping,
            search({
              top: true,
              scrollToMatch: (match, v) => {
                // Once the bar has selected the match and asked for its place.
                queueMicrotask(() => centreTableHit(v, match));
                return EditorView.scrollIntoView(match);
              },
            }),
            // The find bar's own wording is lowercase jargon ("regexp",
            // "all"); these are the words a note app uses for the same things.
            EditorState.phrases.of({
              next: "Next",
              previous: "Previous",
              all: "Select all",
              "match case": "Match case",
              regexp: "Regex",
              "by word": "Whole word",
              replace: "Replace",
              "replace all": "Replace all",
              close: "Close",
            }),
            noteMarkdown([highlightMarkdown, wikilinkSyntax]),
            markdownLanguage.data.of({
              closeBrackets: {
                brackets: ["(", "[", "{", "'", '"', "*", "_", "`"],
              },
            }),
            atomicMarkdownSyntax,
            atomicEditorTheme,
            markKeymap,
            keymap.of([
              ...closeBracketsKeymap,
              ...historyKeymap,
              ...searchKeymap,
              ...markdownKeymap,
              ...defaultKeymap,
            ]),
            // Escape commits and leaves. Under autosave there is nothing to
            // cancel back to.
            Prec.highest(
              keymap.of([
                {
                  key: "Escape",
                  run: (v) => {
                    v.contentDOM.blur();
                    return true;
                  },
                },
              ]),
            ),
            // Ahead of the inline preview, whose own Enter continues a list at
            // the same precedence: the first one listed is asked first, and
            // the suggestions pass on Enter while they are closed (#855).
            completionMenus(
              () => propsRef.current.noteCandidates,
              (note) => propsRef.current.formatNoteLink(note),
            ),
            // Every link a cell draws was written as one.
            tables({
              onLinkClick: (written) =>
                openDestination(linkDestination(written)),
            }),
            tableCells,
            tableReferences,
            tableLinks({
              resolveNote: (target) => propsRef.current.resolveNote(target),
              onOpen: (target) =>
                propsRef.current.onOpenNote({ form: "wikilink", target }),
            }),
            tablePictures((raw, form) =>
              propsRef.current.resolveAssetSrc(raw, form),
            ),
            inlinePreview({ onLinkClick: openWritten }),
            referenceLinks(openDestination),
            readingLook,
            indentedCode,
            wikilinksRef.current.of(wikilinksOf(propsRef)),
            missingNoteLinks(
              (link) => propsRef.current.isMissingNote?.(link) ?? false,
            ),
            focusTracking,
            imageWidgets((raw, form) =>
              propsRef.current.resolveAssetSrc(raw, form),
            ),
            renderedBlocks({
              portals: portalsRef.current,
              resolveAssetSrc: (raw, form) =>
                propsRef.current.resolveAssetSrc(raw, form),
            }),
            callouts,
            highlightColours,
            propsRef.current.touch ? [] : selectionToolbar,
            // The top bar lies over the editor while something is open, so a
            // toolbar for the pane's first line goes under the line (#972).
            tooltips({
              tooltipSpace: (v) => ({
                top: Math.max(0, paneOf(v)?.getBoundingClientRect().top ?? 0),
                left: 0,
                bottom: document.documentElement.clientHeight,
                right: document.documentElement.clientWidth,
              }),
            }),
            searchHighlight,
            tableSearchHits,
            // An empty note said nothing about being a place to type (#844).
            placeholder("Start writing…"),
            EditorView.contentAttributes.of({
              "aria-label": "Note body",
              spellcheck: "true",
            }),
            EditorView.updateListener.of((update) => {
              if (!update.docChanged || applyingExternalRef.current) {
                return;
              }
              propsRef.current.onChange(update.state.doc.toString());
              reportHits(update.state);
            }),
            EditorView.domEventHandlers({
              focus: () => {
                setFocused(true);
                propsRef.current.onFocusChange?.(true);
                return false;
              },
              blur: (_event, v) => {
                setFocused(false);
                propsRef.current.onFocusChange?.(false);
                const doc = v.state.doc.toString();
                if (doc !== committedRef.current) {
                  committedRef.current = doc;
                  propsRef.current.onCommit(doc);
                }
                return false;
              },
              paste: (event, v) => {
                const file = Array.from(event.clipboardData?.files ?? [])[0];
                if (!file) {
                  return false;
                }
                event.preventDefault();
                void uploadFile(v, file);
                return true;
              },
              drop: (event, v) => {
                const file = event.dataTransfer?.files[0];
                if (!file) {
                  return false;
                }
                event.preventDefault();
                const pos = v.posAtCoords({
                  x: event.clientX,
                  y: event.clientY,
                });
                void uploadFile(v, file, pos ?? undefined);
                return true;
              },
            }),
          ],
        }),
      });
      viewRef.current = view;
      return () => {
        view.destroy();
        viewRef.current = null;
      };
      // Mount-only: the document is seeded once and reconciled below.
      // eslint-disable-next-line react-hooks/exhaustive-deps
    }, []);

    // An external document (undo of a save, a reload, a conflict resolution)
    // replaces the text in place, keeping the caret where it still fits.
    useEffect(() => {
      const view = viewRef.current;
      if (!view) {
        return;
      }
      const current = view.state.doc.toString();
      if (current === props.value) {
        committedRef.current = props.value;
        return;
      }
      applyingExternalRef.current = true;
      try {
        const head = Math.min(
          view.state.selection.main.head,
          props.value.length,
        );
        // Outside undo history: a Ctrl+Z straight after a reload or a conflict
        // resolution must not bring the replaced text back and autosave it.
        view.dispatch({
          changes: { from: 0, to: current.length, insert: props.value },
          selection: EditorSelection.cursor(head),
          userEvent: "external",
          annotations: Transaction.addToHistory.of(false),
        });
      } finally {
        applyingExternalRef.current = false;
      }
      committedRef.current = props.value;
      reportHits(view.state);
    }, [props.value, reportHits]);

    useEffect(() => {
      const view = viewRef.current;
      if (!view) {
        return;
      }
      showSearch(view, props.searchQuery, currentHit);
      reportHits(view.state);
    }, [props.searchQuery, currentHit, reportHits]);

    useEffect(() => {
      viewRef.current?.dispatch({ effects: assetsResolved.of() });
    }, [props.assetsResolvedFor, props.linksRevision]);

    const drawnRevisionRef = useRef(props.linksRevision);
    useEffect(() => {
      if (drawnRevisionRef.current !== props.linksRevision) {
        drawnRevisionRef.current = props.linksRevision;
        viewRef.current?.dispatch({
          // The extension remembers each answer for as long as it stays
          // configured, so a new one takes its place.
          effects: wikilinksRef.current.reconfigure(wikilinksOf(propsRef)),
        });
      }
    }, [props.linksRevision]);

    useImperativeHandle(
      ref,
      () => ({
        focus: () => viewRef.current?.focus(),
        blur: () => viewRef.current?.contentDOM.blur(),
        scrollToLine: (line) => {
          const view = viewRef.current;
          if (!view) {
            return;
          }
          const clamped = Math.max(1, Math.min(line, view.state.doc.lines));
          const pos = view.state.doc.line(clamped).from;
          view.dispatch({
            effects: EditorView.scrollIntoView(pos, {
              y: "start",
              yMargin: 24,
            }),
          });
        },
        topLine: (edge) => {
          const view = viewRef.current;
          if (!view) {
            return null;
          }
          const paneTop = paneOf(view)?.getBoundingClientRect().top ?? 0;
          // Measured a little below the edge: `scrollToLine` leaves a 24px
          // margin above its line, so a point nearer the edge named the
          // line before it and each round trip between the views crept
          // one heading up.
          const height = paneTop - view.documentTop;
          if (edge === "exact" && height < -1) return null;
          const block = view.lineBlockAtHeight(
            height + (edge === "exact" ? 1 : 48),
          );
          return view.state.doc.lineAt(block.from).number;
        },
        scrollToHit: (index) => {
          const view = viewRef.current;
          const hit = view && searchHits(view.state)[index];
          if (!hit) {
            return false;
          }
          // Stepping is reading. The caret comes along, to the start of the
          // line, because a link it was left in stays raw.
          view.contentDOM.blur();
          view.dispatch({
            selection: { anchor: view.state.doc.lineAt(hit.from).from },
            effects: EditorView.scrollIntoView(hit.from, { y: "center" }),
          });
          centreTableHit(view, hit);
          return true;
        },
        place: () => viewRef.current && readPlace(viewRef.current),
        returnTo: (place) => {
          if (viewRef.current) {
            returnToPlace(viewRef.current, place);
          }
        },
      }),
      [],
    );

    return (
      <div className="live-editor">
        {/* `atomic-cm-editor` is the class the library's stylesheet keys its
            custom properties and line styling on. */}
        <div ref={hostRef} className="live-editor-host atomic-cm-editor" />
        <WidgetPortals registry={portalsRef.current} />
        {props.touch && focused ? (
          <KeyboardBar getView={() => viewRef.current} />
        ) : null}
      </div>
    );
  },
);
