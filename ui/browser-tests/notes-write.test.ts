import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import { Browser, expectLocator as expect } from './browser.ts';
import { PROCEDURE_PROVIDER, officeLocal, openMarisolAsClinician } from './chart.ts';
import { bindKeyboardTests, typeIntoFocused } from './keyboard.ts';
import {
  answerSections,
  bodyOf,
  chooseNote,
  confirmWithY,
  liveNoteWith,
  liveNotes,
  marker,
  noteCard,
  openNoteMenu,
  postNoteCommand,
} from './notes.ts';

const page = new Browser('prakari-notes-write', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

async function recordExtraction(): Promise<void> {
  await page.press('Space');
  await typeIntoFocused(page, page.getByTestId('quick-line'), 'd 14 x');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Done extraction #14');
  await page.press('Enter');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Done extraction #14');
  await page.press('Escape');
  await page.press('Escape');
}

test('the clinician writes a SOAP note on the visit, signs it, and the Notes card shows its author, provider, signer, teeth and completed procedure', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await recordExtraction();
  await page.press('ArrowRight');
  await expect(page.locator('[data-testid^="tooth-"][aria-pressed="true"]')).toHaveCount(1);
  const tag = marker();
  const sections = { S: `Pain lower left ${tag}`, O: 'Fractured 14', A: 'Non-restorable', P: 'Extract 14' };

  await openNoteMenu(page, 'w');
  await answerSections(page, sections);
  await confirmWithY(page, 'Save note', 'Save note for Marisol Vega, Dr. Naomi Abernathy?');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Note saved');

  const written = await liveNoteWith(page, tag);
  assert.equal(written.body, bodyOf(sections));
  assert.deepEqual(written.teeth, ['1']);
  assert.equal(written.provider_name, PROCEDURE_PROVIDER);
  assert.equal(written.signed, null);
  assert.equal(written.procedure_ids.length, 6);
  const card = noteCard(page, written.id);
  await expect(card.getByTestId('note-text')).toHaveText(bodyOf(sections).replaceAll('\n', ' '));
  await expect(card.getByTestId('note-author')).toHaveText(`${await officeLocal(page, written.recorded_at)} · ${written.author_name}`);
  await expect(card.getByTestId('note-provider')).toHaveText(`Provider ${PROCEDURE_PROVIDER}`);
  await expect(card.getByTestId('note-teeth')).toHaveText('Teeth 1');
  await expect(card.getByTestId('note-procedures')).toHaveText(/^Completed that day: DEMO-EXT(, DEMO-[A-Z]+){5}$/);
  await expect(card.getByTestId('note-signed')).toHaveText('Not signed');

  await openNoteMenu(page, 's');
  await chooseNote(page, 'Note to sign', tag);
  await confirmWithY(page, 'Sign note', `Sign the note by ${written.author_name} of ${written.recorded_at}?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Note signed');
  const signed = await liveNoteWith(page, tag);
  assert.ok(signed.signed);
  assert.equal(signed.signed.signer_name, written.author_name);
  await expect(card.getByTestId('note-signed')).toHaveText(`Signed by ${signed.signed.signer_name} · ${await officeLocal(page, signed.signed.signed_at)}`);
  await expect(card).toHaveAttribute('data-signed', 'true');
});

test('writing with all four sections blank is refused with a message and saves nothing', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const before = (await liveNotes(page)).length;
  await openNoteMenu(page, 'w');
  await answerSections(page, {});
  await expect(page.getByTestId('chart-status')).toHaveText('Write at least one of Subjective, Objective, Assessment or Plan.');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal((await liveNotes(page)).length, before);
});

async function writeSingleSection(text: string): Promise<string> {
  await openNoteMenu(page, 'w');
  await answerSections(page, { S: text });
  await confirmWithY(page, 'Save note', 'Save note for Marisol Vega, Dr. Naomi Abernathy?');
  const note = await liveNoteWith(page, text);
  await expect(noteCard(page, note.id)).toHaveCount(1);
  return note.id;
}

test('when another seat signs during confirmation, the refusal stays visible and the card shows the signature', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const tag = marker();
  const id = await writeSingleSection(tag);
  const note = await liveNoteWith(page, tag);
  const card = noteCard(page, id);
  await expect(card).toHaveAttribute('data-signed', 'false');
  await openNoteMenu(page, 's');
  await chooseNote(page, 'Note to sign', tag);
  await expect(page.getByTestId('menu-title')).toHaveText('Sign note');
  const signed = await postNoteCommand(page, { command: 'sign_note', note_id: id, revision_hash: note.revision_hash });
  assert.equal(signed.ok, true);
  await page.press('y');
  await expect(page.getByTestId('chart-status')).toHaveText('That note is already signed. Correct the note to sign a new version.');
  await expect(card).toHaveAttribute('data-signed', 'true');
});

test('a signed note is no longer offered for signing while an unsigned one still is', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const signedTag = marker();
  const waitingTag = marker();
  const signedId = await writeSingleSection(`Recall ${signedTag}`);
  const waitingId = await writeSingleSection(`Recall ${waitingTag}`);
  const written = await liveNoteWith(page, signedTag);
  await openNoteMenu(page, 's');
  await chooseNote(page, 'Note to sign', signedTag);
  await confirmWithY(page, 'Sign note', `Sign the note by ${written.author_name} of ${written.recorded_at}?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Note signed');
  assert.ok((await liveNoteWith(page, signedTag)).signed);
  await expect(noteCard(page, signedId)).toHaveCount(0);
  await expect(noteCard(page, waitingId)).toHaveAttribute('data-signed', 'false');
  await openNoteMenu(page, 's');
  await expect(page.getByTestId('menu-title')).toHaveText('Note to sign');
  await expect(page.getByTestId(`menu-row-${waitingId}`)).toHaveCount(1);
  await expect(page.getByTestId(`menu-row-${signedId}`)).toHaveCount(0);
});
