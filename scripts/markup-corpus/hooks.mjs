// Lets Node load the current client's TypeScript sources directly (native
// type stripping): resolves its path aliases and extensionless imports.
import { registerHooks } from "node:module";
import { existsSync, statSync } from "node:fs";
import { pathToFileURL, fileURLToPath } from "node:url";
import path from "node:path";

const src = process.env.OWNCORD_CLIENT_SRC;
const ALIASES = { "@lib/": "lib/", "@stores/": "stores/", "@pages/": "pages/" };

function sourceFile(file) {
  for (const candidate of [file, `${file}.ts`, path.join(file, "index.ts")]) {
    if (existsSync(candidate) && !statSync(candidate).isDirectory()) return candidate;
  }
  return null;
}

registerHooks({
  resolve(specifier, context, next) {
    let file = null;
    for (const [alias, dir] of Object.entries(ALIASES)) {
      if (specifier.startsWith(alias)) {
        file = sourceFile(path.join(src, dir, specifier.slice(alias.length)));
      }
    }
    const relative = specifier.startsWith("./") || specifier.startsWith("../");
    if (file === null && relative && context.parentURL?.startsWith("file:")) {
      file = sourceFile(path.resolve(path.dirname(fileURLToPath(context.parentURL)), specifier));
    }
    return file === null ? next(specifier, context) : { url: pathToFileURL(file).href, shortCircuit: true };
  },
});

// The preference helpers read localStorage when the time format is asked for.
globalThis.localStorage = {
  getItem: () => null,
  setItem: () => {},
  removeItem: () => {},
  key: () => null,
  length: 0,
  clear: () => {},
};
