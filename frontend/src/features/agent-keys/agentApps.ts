// What to paste into which agent, with the address and the key filled in.

export type AppId = "claude" | "codex" | "openclaw" | "hermes" | "other";

export type AppBlock = {
  id: AppId;
  label: string;
  /** Where the text goes. */
  where: string;
  text: string;
};

export const blocksFor = (address: string, key: string): AppBlock[] => [
  {
    id: "claude",
    label: "Claude Code",
    where: "Paste this in a terminal.",
    text: `claude mcp add --transport http --scope user hatchdoor ${address} --header "Authorization: Bearer ${key}"`,
  },
  {
    id: "codex",
    label: "Codex",
    where: "Add this to ~/.codex/config.toml.",
    text: [
      "[mcp_servers.hatchdoor]",
      `url = "${address}"`,
      `http_headers = { Authorization = "Bearer ${key}" }`,
    ].join("\n"),
  },
  {
    id: "openclaw",
    label: "OpenClaw",
    where: "Add this to ~/.openclaw/openclaw.json.",
    text: [
      '{ "mcp": { "servers": { "hatchdoor": {',
      `  "url": "${address}",`,
      '  "transport": "streamable-http",',
      `  "headers": { "Authorization": "Bearer ${key}" }`,
      "} } } }",
    ].join("\n"),
  },
  {
    id: "hermes",
    label: "Hermes",
    where: "Add this to ~/.hermes/config.yaml.",
    text: [
      "mcp_servers:",
      "  hatchdoor:",
      `    url: "${address}"`,
      "    headers:",
      `      Authorization: "Bearer ${key}"`,
    ].join("\n"),
  },
  {
    id: "other",
    label: "Another app",
    where: "Any app that speaks MCP over HTTP takes these two.",
    text: `Address        ${address}\nAuthorization  Bearer ${key}`,
  },
];
