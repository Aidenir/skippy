// Skipper loads this into every Pi that it starts. Pi never asks before it does something, so
// this asks Skipper, and it gives Pi the tools of the chat. `pi_driver.rs` is the other side.
// Skipper sends no message before it has heard from here.

import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { VERSION } from "@earendil-works/pi-coding-agent";

const toolsFile = process.env.SKIPPER_TOOLS;
// Not for the commands that Pi runs.
delete process.env.SKIPPER_TOOLS;

/** Where Pi's own tools would look for this file. */
function places(path, folder) {
  const place = (path) => {
    if (path === "~" || path.startsWith("~/")) return join(homedir(), path.slice(1));
    if (path.startsWith("file://")) return fileURLToPath(path);
    return resolve(folder, path);
  };
  // Pi tries this too if there is no such file.
  const plain = path.replace(/[\u00A0\u2000-\u200A\u202F\u205F\u3000]/g, " ");
  return plain === path ? [place(path)] : [place(path), place(plain)];
}

export default function (pi) {
  if (toolsFile) {
    const { mcpServers } = JSON.parse(readFileSync(toolsFile, "utf8"));
    for (const [name, server] of Object.entries(mcpServers)) {
      // An older Pi does not have this, and is refused because of its version.
      pi.registerMcpServer?.(name, { ...server, exposure: "direct" });
    }
  }

  pi.on("session_start", (_event, ctx) => {
    ctx.ui.notify(`skipper-hello ${VERSION}`);
  });

  // Pi does not run the tool if this throws.
  pi.on("tool_call", async (event, ctx) => {
    const { path } = event.input;
    const about = {
      id: event.toolCallId,
      tool: event.toolName,
      input: event.input,
      files: typeof path === "string" ? places(path, ctx.cwd) : [],
    };
    const answer = await ctx.ui.input("skipper-permission", JSON.stringify(about), {
      signal: ctx.signal,
    });
    if (answer === "yes") return undefined;
    return { block: true, reason: answer || "Skipper did not allow this." };
  });
}
