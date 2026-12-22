// Serve the web/ build that CI made for a pull request, so it can be tried
// without a Rust toolchain. Usage: node tools/preview.mjs <pr-number>
// Needs the GitHub CLI (gh), signed in.
import { execFile } from 'node:child_process';
import { mkdtemp, readdir } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { serveDir } from './server.mjs';

const run = promisify(execFile);
const PORT = 5182;

// Latest successful ci run for the PR's head commit. `runs` is the parsed
// output of `gh run list --json databaseId,headSha,conclusion,status,createdAt`.
export function pickRun(runs, headSha) {
  const ok = runs
    .filter((r) => r.headSha === headSha && r.status === 'completed' && r.conclusion === 'success')
    .sort((a, b) => Date.parse(b.createdAt) - Date.parse(a.createdAt));
  return ok[0] ?? null;
}

export const artifactName = (pr) => `web-pr-${pr}`;

// Directory inside a download that holds index.html (gh may or may not nest it).
export function findWebRoot(entries) {
  if (entries.includes('index.html')) return '.';
  const dirs = entries.filter((e) => !e.includes('.'));
  return dirs.length === 1 ? dirs[0] : null;
}

async function gh(args) {
  try {
    return (await run('gh', args)).stdout;
  } catch (e) {
    if (e.code === 'ENOENT') {
      throw new Error('The GitHub CLI (gh) is not installed. Install it from https://cli.github.com/ and run "gh auth login".');
    }
    throw new Error(`gh ${args.slice(0, 2).join(' ')} failed: ${(e.stderr || e.message).trim()}`);
  }
}

async function main(arg) {
  const pr = Number(arg);
  if (!Number.isInteger(pr) || pr < 1) throw new Error('Usage: node tools/preview.mjs <pr-number>');

  const { headRefOid, state } = JSON.parse(await gh(['pr', 'view', String(pr), '--json', 'headRefOid,state']));
  if (state !== 'OPEN') console.warn(`Note: PR #${pr} is ${state.toLowerCase()}; its artifact may have expired.`);

  const runs = JSON.parse(await gh([
    'run', 'list', '--workflow', 'ci.yml', '--commit', headRefOid, '--limit', '20',
    '--json', 'databaseId,headSha,conclusion,status,createdAt',
  ]));
  const chosen = pickRun(runs, headRefOid);
  if (!chosen) throw new Error(`No successful CI run for ${headRefOid.slice(0, 7)} yet. Wait for CI on PR #${pr} to finish.`);

  const dir = await mkdtemp(join(tmpdir(), `webla-pr${pr}-`));
  await gh(['run', 'download', String(chosen.databaseId), '--name', artifactName(pr), '--dir', dir]);
  const sub = findWebRoot(await readdir(dir));
  if (sub === null) throw new Error(`Artifact ${artifactName(pr)} has no index.html.`);

  serveDir(join(dir, sub), PORT, () => {
    console.log(`PR #${pr} at commit ${headRefOid.slice(0, 7)}`);
    console.log(`http://localhost:${PORT}/  (add ?demo or ?demo=sensors)`);
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main(process.argv[2]).catch((e) => {
    console.error(e.message);
    process.exit(1);
  });
}
