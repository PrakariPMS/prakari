import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import { Browser, expectLocator as expect } from './browser.ts';
import { officeLocal, openMarisolAsClinician } from './chart.ts';
import { bindKeyboardTests } from './keyboard.ts';
import {
  answer,
  bodyOf,
  chooseNote,
  confirmWithY,
  liveNoteWith,
  marker,
  noteCard,
  openNoteMenu,
  postNoteCommand,
  seedSignedNote,
} from './notes.ts';

const page = new Browser('prakari-notes-correct', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const WRONG_TOOTH = 'Wrong tooth charted';
const SAVE_CORRECTION = 'Save correction for Marisol Vega?';

async function startCorrection(tag: string, reason: string): Promise<void> {
  await openNoteMenu(page, 'c');
  await chooseNote(page, 'Note to correct', tag);
  await answer(page, 'Reason', reason);
}

async function keepPrefilled(title: string, expected: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await expect(page.getByTestId('menu-filter')).toHaveValue(expected);
  await page.press('Enter');
}

async function appendToPrefilled(title: string, expected: string, appended: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await expect(page.getByTestId('menu-filter')).toHaveValue(expected);
  let value = expected;
  for (const character of appended) {
    await page.press(character === ' ' ? 'Space' : character);
    value += character;
    await expect(page.getByTestId('menu-filter')).toHaveValue(value);
  }
  await page.press('Enter');
}

async function earlierMeta(original: Awaited<ReturnType<typeof seedSignedNote>>): Promise<string> {
  assert.ok(original.signed);
  const written = await officeLocal(page, original.recorded_at);
  const signedAt = await officeLocal(page, original.signed.signed_at);
  return `${original.author_name} · ${written} · Signed by ${original.signed.signer_name} · ${signedAt}`;
}

test('a correction without a reason is refused and the signed note is left as it was', async () => {
  await openMarisolAsClinician(page);
  const tag = marker();
  const original = await seedSignedNote(page, `Restoration ${tag}`);
  await page.startKeyboardOnly();
  await startCorrection(tag, '');
  await expect(page.getByTestId('chart-status')).toHaveText('A correction needs a reason.');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  const unchanged = await liveNoteWith(page, tag);
  assert.equal(unchanged.revisions.length, 1);
  assert.equal(unchanged.revision_event_id, original.revision_event_id);
  assert.equal(unchanged.body, original.body);
});

test('the server refuses a correction of a signed note that carries no reason', async () => {
  await openMarisolAsClinician(page);
  const tag = marker();
  const original = await seedSignedNote(page, `Restoration ${tag}`);
  await page.startKeyboardOnly();
  const refused = await postNoteCommand(page, { command: 'add_note_revision', note_id: original.id, body: 'S: changed' });
  assert.equal(refused.ok, false);
  assert.deepEqual(refused.body, { error: 'reason_required', message: 'Enter a reason for this change.' });
  assert.equal((await liveNoteWith(page, tag)).revisions.length, 1);
});

test('a correction with a reason keeps both versions in order with the reason and the original signer and offers Sign again', async () => {
  await openMarisolAsClinician(page);
  const tag = marker();
  const original = await seedSignedNote(page, `Restoration ${tag}`);
  await page.startKeyboardOnly();

  await startCorrection(tag, WRONG_TOOTH);
  await appendToPrefilled('Subjective', `Restoration ${tag}`, ' on tooth 19');
  await keepPrefilled('Objective', 'Composite on 3');
  await keepPrefilled('Assessment', '');
  await keepPrefilled('Plan', '');
  await confirmWithY(page, 'Save correction', SAVE_CORRECTION);
  await expect(page.getByTestId('menu-title')).toHaveText('Sign corrected note');

  const corrected = await liveNoteWith(page, tag);
  assert.equal(corrected.revisions.length, 2);
  assert.equal(corrected.revisions[1].reason, WRONG_TOOTH);
  assert.equal(corrected.body, bodyOf({ S: `Restoration ${tag} on tooth 19`, O: 'Composite on 3' }));
  assert.equal(corrected.signed, null);
  const card = noteCard(page, corrected.id);
  await expect(card.getByTestId('note-text')).toHaveText(`S: Restoration ${tag} on tooth 19 O: Composite on 3`);
  await expect(card.getByTestId('note-reason')).toHaveText(`Correction reason: ${WRONG_TOOTH}`);
  await expect(card.getByTestId('note-author')).toHaveText(`${await officeLocal(page, corrected.recorded_at)} · ${corrected.author_name}`);
  await expect(card.getByTestId('note-signed')).toHaveText('Not signed');
  await expect(card.getByTestId('note-revision')).toHaveCount(1);
  await expect(card.getByTestId('note-revision-text')).toHaveText(`S: Restoration ${tag} O: Composite on 3`);
  await expect(card.getByTestId('note-revision-meta')).toHaveText(await earlierMeta(original));

  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await openNoteMenu(page, 's');
  await expect(page.getByTestId('menu-title')).toHaveText('Note to sign');
  await expect(page.getByTestId(`menu-row-${corrected.id}`)).toHaveCount(1);
});

test('the sign menu lists an unsigned note and does not offer a note that is already signed', async () => {
  await openMarisolAsClinician(page);
  const tag = marker();
  const signed = await seedSignedNote(page, `Signed ${tag}`);
  const written = await postNoteCommand(page, { command: 'add_note_revision', body: bodyOf({ S: `Waiting ${tag}` }) });
  assert.equal(written.ok, true);
  const waiting = await liveNoteWith(page, `Waiting ${tag}`);
  await page.startKeyboardOnly();

  await openNoteMenu(page, 's');
  await expect(page.getByTestId('menu-title')).toHaveText('Note to sign');
  await expect(page.getByTestId(`menu-row-${waiting.id}`)).toHaveCount(1);
  await expect(page.getByTestId(`menu-row-${signed.id}`)).toHaveCount(0);
});

test('signing from the offer after a correction signs the corrected text and keeps the original signer on the earlier version', async () => {
  await openMarisolAsClinician(page);
  const tag = marker();
  const original = await seedSignedNote(page, `Restoration ${tag}`);
  await page.startKeyboardOnly();

  await startCorrection(tag, WRONG_TOOTH);
  await keepPrefilled('Subjective', `Restoration ${tag}`);
  await keepPrefilled('Objective', 'Composite on 3');
  await keepPrefilled('Assessment', '');
  await keepPrefilled('Plan', '');
  await confirmWithY(page, 'Save correction', SAVE_CORRECTION);
  const unsigned = await liveNoteWith(page, tag);
  await confirmWithY(page, 'Sign corrected note', `Sign the note by ${unsigned.author_name} of ${unsigned.recorded_at}?`);

  const signed = await liveNoteWith(page, tag);
  assert.ok(signed.signed);
  const card = noteCard(page, signed.id);
  await expect(card.getByTestId('note-signed')).toHaveText(`Signed by ${signed.signed.signer_name} · ${await officeLocal(page, signed.signed.signed_at)}`);
  await expect(card.getByTestId('note-revision-meta')).toHaveText(await earlierMeta(original));
});

test('a refused sign shows the message the server sent even when refreshing the notes fails', async () => {
  await openMarisolAsClinician(page);
  const tag = marker();
  const written = await postNoteCommand(page, { command: 'add_note_revision', body: bodyOf({ S: `Refused ${tag}` }) });
  assert.equal(written.ok, true);
  const note = await liveNoteWith(page, tag);
  await page.startKeyboardOnly();
  await openNoteMenu(page, 's');
  await chooseNote(page, 'Note to sign', tag);
  const message = 'That note changed since it was shown. Reload the notes and sign again.';
  await page.setFetchRules([
    {
      urlIncludes: '/commands',
      method: 'POST',
      skipBodyIncludes: 'add_note_revision',
      respond: { status: 409, body: { error: 'note_revision_not_found', message } },
    },
    { urlIncludes: '/notes', method: 'GET', respond: { status: 503, body: { error: 'unavailable' } } },
  ]);
  await confirmWithY(page, 'Sign note', `Sign the note by ${note.author_name} of ${note.recorded_at}?`);
  await expect(page.getByTestId('chart-status')).toHaveText(message);
  await expect(page.getByTestId('notes-card')).toHaveCount(0);
  await page.setFetchRules([]);
  assert.equal((await liveNoteWith(page, tag)).signed, null);
});
