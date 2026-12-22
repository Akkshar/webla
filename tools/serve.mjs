// Zero-dependency static server for web/. Usage: node tools/serve.mjs [port]
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { serveDir } from './server.mjs';

const root = resolve(fileURLToPath(new URL('../web', import.meta.url)));
const port = Number(process.argv[2] ?? process.env.PORT ?? 5181);

serveDir(root, port, () => console.log(`webla on http://localhost:${port}/`));
