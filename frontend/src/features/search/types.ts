import type { NoteMetadata, VaultId } from "../../types";

export type SearchMode = "semantic" | "keyword";

/** The ranking a response actually ran. A `#tag` query always runs as a tag
 * match and reports `tag`, whatever mode it asked for; callers cannot request
 * it. */
export type SearchResponseMode = SearchMode | "tag";

export interface OutboundLink {
  slug: string;
  title: string;
}

export interface SearchResult {
  vault_id: VaultId;
  chunk_id: number;
  note_slug: string;
  note_title: string;
  note_path: string;
  heading_path: string | null;
  content: string;
  score: number;
  layer: string | null;
  outbound_links: OutboundLink[];
  metadata?: NoteMetadata;
}

export type SearchSelection = {
  vaultId: VaultId;
  slug: string;
  query: string;
  matchKind: string;
};

/** Per Vault, whether it holds a close match: `false` when nothing in it is
 * nearer than meaningless text gets. A Vault the server did not compare has no
 * entry (#846). */
export type CloseMatch = Record<VaultId, boolean>;

export interface SearchResponse {
  mode: SearchResponseMode;
  results: SearchResult[];
  /** Absent when nothing was compared: a Keyword or tag answer, a search model
   * other than the built-in Gemma, or one that has only just loaded. */
  close_match?: CloseMatch;
}
