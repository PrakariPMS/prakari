import assert from 'node:assert/strict';

import type { ChartNotePayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdOf, pageJson } from './chart.ts';
import { pressSequence, typeIntoFocused } from './keyboard.ts';

const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

export type Sections = { S: string; O: string; A: string; P: string };

export function marker(): string {
  let text = '';
  for (let index = 0; index < 10; index += 1) text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
  return text;
}

export function bodyOf(sections: Partial<Sections>): string {
  return (['S', 'O', 'A', 'P'] as const).flatMap((letter) => (sections[letter] ? [`${letter}: ${sections[letter]}`] : [])).join('\n');
}

export async function liveNotes(page: Browser): Promise<ChartNotePayload[]> {
  const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/notes`);
  assert.equal(response.ok, true);
  return response.body as ChartNotePayload[];
}

export async function liveNoteWith(page: Browser, text: string): Promise<ChartNotePayload> {
  const found = (await liveNotes(page)).find((note) => note.body.includes(text));
  assert.ok(found, `no note contains ${text}`);
  return found;
}

export async function openNoteMenu(page: Browser, letter: 'w' | 's' | 'c'): Promise<void> {
  await pressSequence(page, ['Control+k', 'r', 'n', letter]);
}

export async function answer(page: Browser, title: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  if (text !== '') await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

export async function answerSections(page: Browser, sections: Partial<Sections>): Promise<void> {
  await answer(page, 'Subjective', sections.S ?? '');
  await answer(page, 'Objective', sections.O ?? '');
  await answer(page, 'Assessment', sections.A ?? '');
  await answer(page, 'Plan', sections.P ?? '');
}

export async function chooseNote(page: Browser, prompt: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(prompt);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

export async function confirmWithY(page: Browser, title: string, sentence: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText(sentence);
  await page.press('y');
}

export function noteCard(page: Browser, noteId: string) {
  return page.locator(`[data-testid="note"][data-note-id="${noteId}"]`);
}

export async function postNoteCommand(page: Browser, command: Record<string, unknown>): Promise<{ ok: boolean; status: number; body: unknown }> {
  return pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands: [command] },
  });
}

export async function seedSignedNote(page: Browser, text: string): Promise<ChartNotePayload> {
  const written = await postNoteCommand(page, { command: 'add_note_revision', body: bodyOf({ S: text, O: 'Composite on 3' }) });
  assert.equal(written.ok, true);
  const unsigned = await liveNoteWith(page, text);
  const signed = await postNoteCommand(page, { command: 'sign_note', note_id: unsigned.id, revision_hash: unsigned.revision_hash });
  assert.equal(signed.ok, true);
  return liveNoteWith(page, text);
}
