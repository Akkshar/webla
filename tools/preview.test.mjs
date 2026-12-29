// Run and artifact selection for tools/preview.mjs, with gh output stubbed.
import test from 'node:test';
import assert from 'node:assert/strict';
import { artifactName, findWebRoot, pickRun } from './preview.mjs';

const run = (id, headSha, conclusion, createdAt, status = 'completed') => ({ databaseId: id, headSha, conclusion, status, createdAt });

test('pickRun takes the newest successful run for the head commit', () => {
  const runs = [
    run(1, 'aaa', 'success', '2026-01-01T10:00:00Z'),
    run(2, 'aaa', 'success', '2026-01-01T11:00:00Z'),
    run(3, 'aaa', 'failure', '2026-01-01T12:00:00Z'),
    run(4, 'bbb', 'success', '2026-01-01T13:00:00Z'),
  ];
  assert.equal(pickRun(runs, 'aaa').databaseId, 2);
});

test('pickRun ignores runs that are unfinished, failed or for another commit', () => {
  const runs = [
    run(1, 'aaa', null, '2026-01-01T10:00:00Z', 'in_progress'),
    run(2, 'aaa', 'cancelled', '2026-01-01T11:00:00Z'),
    run(3, 'bbb', 'success', '2026-01-01T12:00:00Z'),
  ];
  assert.equal(pickRun(runs, 'aaa'), null);
  assert.equal(pickRun([], 'aaa'), null);
});

test('artifactName matches the CI upload name', () => {
  assert.equal(artifactName(27), 'web-pr-27');
});

test('findWebRoot handles flat and nested downloads', () => {
  assert.equal(findWebRoot(['index.html', 'core.wasm']), '.');
  assert.equal(findWebRoot(['web-pr-27']), 'web-pr-27');
  assert.equal(findWebRoot(['a', 'b']), null);
  assert.equal(findWebRoot([]), null);
});
