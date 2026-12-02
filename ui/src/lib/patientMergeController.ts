import { mergePatients, previewPatientMerge, searchPeople } from './api/api.ts';
import type { PatientMergePreviewPayload } from './api/types.ts';
import type { Card, CardEvent } from './cardRequest.ts';
import { beginPost, isLive, isPosting, release } from './cardUse.ts';
import { failureText } from './failureText.ts';
import { newIdempotencyKey } from './idempotency.ts';
import { MenuCancel, type MenuSurface } from './menu/controller.ts';
import type { CurrentPatient, SelectOption } from './menu/model.ts';
import { displayName } from './time.ts';

export type PatientMergeView = {
  preview: PatientMergePreviewPayload;
  error: string | null;
};

export type PatientMergeControllerDeps = {
  getCard: () => Card<PatientMergeView>;
  setCard: (card: Card<PatientMergeView>) => void;
  step: (event: CardEvent<PatientMergeView>) => void;
  close: () => void;
  closeOtherCards: () => void;
  closePatientCard: () => void;
  getCurrentPatient: () => CurrentPatient | null;
  getPrivacy: () => boolean;
  clearToast: () => void;
  showToast: (text: string) => void;
  bumpAfterMerge: () => void;
  openMergedTargetPatient: (targetPatientId: string) => Promise<void>;
  menu: Pick<MenuSurface, 'select' | 'input' | 'wait'>;
  reportFailure: (error: unknown) => void;
};

export function createPatientMergeController(deps: PatientMergeControllerDeps) {
  async function openPreview(sourcePatientId: string, targetPatientId: string): Promise<void> {
    deps.clearToast();
    deps.closeOtherCards();
    deps.step({ type: 'open' });
    const token = deps.getCard().token;
    try {
      const preview = await previewPatientMerge({
        source_patient_id: sourcePatientId,
        target_patient_id: targetPatientId,
      });
      if (!isLive(deps.getCard(), token)) return;
      deps.step({ type: 'loaded', token, view: { preview, error: null } });
    } catch (error) {
      const live = isLive(deps.getCard(), token);
      deps.step({ type: 'failed', token });
      if (live) deps.reportFailure(error);
    }
  }

  async function start(): Promise<void> {
    const source = deps.getCurrentPatient();
    if (source === null) return;
    deps.closePatientCard();
    deps.clearToast();
    try {
      const query = (await deps.menu.input('Find duplicate patient to merge with')).trim();
      if (query === '') {
        deps.showToast('Enter a patient name to search.');
        return;
      }
      const matches = await deps.menu.wait(searchPeople(query, 8));
      const candidates = matches.filter((person) => person.patient_id !== source.patientId);
      if (candidates.length === 0) {
        deps.showToast(`No other active patient matched "${query}".`);
        return;
      }
      const options = candidates.map((person, index): SelectOption => {
        const meta = [person.birth_date, person.chart_number ? `Chart ${person.chart_number}` : null]
          .filter((item): item is string => item !== null && item !== '')
          .join(' · ');
        const option: SelectOption = {
          id: person.patient_id,
          label: person.display_name,
          glyph: 'user',
        };
        if (meta !== '') option.description = meta;
        if (index < 9) option.key = String(index + 1);
        return option;
      });
      const picked = await deps.menu.select(options, { prompt: 'Choose patient to merge with' });
      if (typeof picked !== 'string') return;
      await openPreview(source.patientId, picked);
    } catch (error) {
      if (error instanceof MenuCancel) return;
      deps.reportFailure(error);
    }
  }

  async function swapDirection(): Promise<void> {
    const card = deps.getCard();
    const shown = card.view;
    if (shown === null || isPosting(card)) return;
    await openPreview(shown.preview.target.patient_id, shown.preview.source.patient_id);
  }

  async function confirm(reason: string): Promise<void> {
    const card = deps.getCard();
    const shown = card.view;
    const posting = beginPost(card);
    if (shown === null || posting === null) return;
    deps.setCard(posting);
    const token = posting.token;
    const sourceName = shown.preview.source.display_name;
    try {
      const result = await mergePatients({
        idempotency_key: newIdempotencyKey(),
        source_patient_id: shown.preview.source.patient_id,
        target_patient_id: shown.preview.target.patient_id,
        reason,
      });
      if (!isLive(deps.getCard(), token)) return;
      deps.close();
      deps.bumpAfterMerge();
      await deps.openMergedTargetPatient(result.target_patient_id);
      const privacy = deps.getPrivacy();
      deps.showToast(
        `Merged ${displayName(sourceName, privacy)} into ${displayName(result.target_display_name, privacy)}`,
      );
    } catch (error) {
      if (!isLive(deps.getCard(), token)) return;
      deps.setCard(release(deps.getCard(), token));
      deps.step({
        type: 'settled',
        token,
        view: { ...shown, error: failureText(error) },
      });
    }
  }

  return { openPreview, start, swapDirection, confirm };
}
