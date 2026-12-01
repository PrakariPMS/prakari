export type TrackStep = {
  id: 'booked' | 'confirmed' | 'waiting' | 'in-chair' | 'out';
  label: string;
  state: 'done' | 'current' | 'later';
};

const STEPS: readonly { id: TrackStep['id']; label: string }[] = [
  { id: 'booked', label: 'Booked' },
  { id: 'confirmed', label: 'Confirmed' },
  { id: 'waiting', label: 'Waiting' },
  { id: 'in-chair', label: 'In chair' },
  { id: 'out', label: 'Out' },
];

export function visitTrack(input: { confirmation: string; flow: string | null; status: string }): TrackStep[] {
  let current = 0;
  if (input.status === 'completed' || input.flow === 'checked_out') current = 4;
  else if (input.flow === 'seated') current = 3;
  else if (input.flow === 'arrived') current = 2;
  else if (input.confirmation === 'confirmed') current = 1;
  return STEPS.map((step, index) => ({
    id: step.id,
    label: step.label,
    state: index < current ? 'done' : index === current ? 'current' : 'later',
  }));
}

export type FooterAction = {
  id: 'confirm' | 'arrive' | 'seat' | 'check_out' | 'reschedule';
  label: string;
  key: string;
  cap: string;
  route: string;
};

const CONFIRM: FooterAction = { id: 'confirm', label: 'Confirm', key: 'c', cap: 'C', route: 'appointment.confirm' };
const ARRIVE: FooterAction = { id: 'arrive', label: 'Mark arrived', key: 'r', cap: 'R', route: 'appointment.arrive' };
const SEAT: FooterAction = { id: 'seat', label: 'Seat', key: 's', cap: 'S', route: 'appointment.seat' };
const CHECK_OUT: FooterAction = { id: 'check_out', label: 'Check out', key: 'o', cap: 'O', route: 'appointment.check_out' };
const RESCHEDULE: FooterAction = { id: 'reschedule', label: 'Reschedule', key: 'm', cap: 'M', route: 'appointment.reschedule' };

export function footerActions(allowed: readonly string[], chairName: string | null): { primary: FooterAction | null; secondary: FooterAction | null } {
  const has = (id: string) => allowed.includes(id);
  let primary: FooterAction | null = null;
  if (has('arrive')) primary = { ...ARRIVE };
  else if (has('seat')) primary = { ...SEAT, label: chairName ? `Seat in ${chairName}` : 'Seat' };
  else if (has('check_out')) primary = { ...CHECK_OUT };
  else if (has('confirm')) primary = { ...CONFIRM };
  else if (has('reschedule')) primary = { ...RESCHEDULE };
  const secondary = has('reschedule') && primary?.id !== 'reschedule' ? { ...RESCHEDULE } : null;
  return { primary, secondary };
}
