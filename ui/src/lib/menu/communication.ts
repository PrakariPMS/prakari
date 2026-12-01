import type { CommunicationChannelPayload } from '../api/types.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, type NoteFlow } from './notes.ts';

export const PROMPT_COMMUNICATION = 'Communication';
export const PROMPT_CHANNEL = 'Preferred channel';
export const PROMPT_VOICEMAIL = 'Voicemail';
export const PROMPT_SAVE_PREFERENCE = 'Save preference';
export const PROMPT_MARKETING_CONSENT = 'Marketing consent';

const PREFERENCE = 'preference';
const MARKETING = 'marketing';
const ALLOW_VOICEMAIL = 'yes';
const NO_VOICEMAIL = 'no';
const OPT_OUT = 'opt_out';
const ALLOW_MARKETING = 'allow';

export const CHANNEL_LABEL: Readonly<Record<CommunicationChannelPayload, string>> = {
  text: 'Text',
  phone: 'Phone',
  email: 'Email',
  mail: 'Mail',
};

export function deliveryRuleLabel(channel: CommunicationChannelPayload, allowVoicemail: boolean): string {
  const base = channel === 'text' ? 'Text only' : CHANNEL_LABEL[channel];
  return allowVoicemail ? base : `${base} \u00B7 no voicemail`;
}

const ACTION_OPTIONS: readonly SelectOption[] = [
  { id: PREFERENCE, label: 'Contact preference', key: 'c', glyph: 'user' },
  { id: MARKETING, label: 'Marketing consent', key: 'o', glyph: 'x' },
];

const CHANNEL_OPTIONS: readonly SelectOption[] = [
  { id: 'text', label: CHANNEL_LABEL.text, key: 't', glyph: 'user' },
  { id: 'phone', label: CHANNEL_LABEL.phone, key: 'p', glyph: 'user' },
  { id: 'email', label: CHANNEL_LABEL.email, key: 'e', glyph: 'user' },
  { id: 'mail', label: CHANNEL_LABEL.mail, key: 'm', glyph: 'user' },
];

const VOICEMAIL_OPTIONS: readonly SelectOption[] = [
  { id: ALLOW_VOICEMAIL, label: 'Allow voicemail', key: 'y', glyph: 'check' },
  { id: NO_VOICEMAIL, label: 'Never voicemail', key: 'n', glyph: 'x' },
];

const MARKETING_OPTIONS: readonly SelectOption[] = [
  { id: OPT_OUT, label: 'Opt out of marketing', key: 'd', glyph: 'x' },
  { id: ALLOW_MARKETING, label: 'Allow marketing', key: 'a', glyph: 'check' },
];

export type CommunicationFlow = {
  menu: Pick<NoteFlow['menu'], 'select' | 'input'>;
  patientName: string;
  savePreference(channel: CommunicationChannelPayload, allowVoicemail: boolean): Promise<void>;
  saveMarketingConsent(optedOut: boolean): Promise<void>;
};

export async function runCommunication(flow: CommunicationFlow): Promise<string> {
  const action = await ask(flow, ACTION_OPTIONS, PROMPT_COMMUNICATION);
  if (action === PREFERENCE) {
    const channel = (await ask(flow, CHANNEL_OPTIONS, PROMPT_CHANNEL)) as CommunicationChannelPayload;
    const voicemail = await ask(flow, VOICEMAIL_OPTIONS, PROMPT_VOICEMAIL);
    const allowVoicemail = voicemail === ALLOW_VOICEMAIL;
    const rule = deliveryRuleLabel(channel, allowVoicemail);
    await confirm(
      flow,
      PROMPT_SAVE_PREFERENCE,
      `Save communication preference for ${flow.patientName}: ${rule}?`,
    );
    await flow.savePreference(channel, allowVoicemail);
    return `Saved communication preference for ${flow.patientName}: ${rule}.`;
  }
  const choice = await ask(flow, MARKETING_OPTIONS, PROMPT_MARKETING_CONSENT);
  const optedOut = choice === OPT_OUT;
  if (optedOut) {
    await confirm(
      flow,
      PROMPT_MARKETING_CONSENT,
      `Opt ${flow.patientName} out of marketing messages? Appointment reminders still apply.`,
    );
    await flow.saveMarketingConsent(true);
    return `Opted ${flow.patientName} out of marketing messages.`;
  }
  await confirm(flow, PROMPT_MARKETING_CONSENT, `Allow marketing messages for ${flow.patientName}?`);
  await flow.saveMarketingConsent(false);
  return `Allowed marketing messages for ${flow.patientName}.`;
}
