export type AppointmentUndo = { appointmentId: string; eventId: string };

export function appointmentUndoOf(
  toast: { appointmentId: string | null; eventId: string | null } | null,
): AppointmentUndo | null {
  if (toast === null || toast.appointmentId === null || toast.eventId === null) return null;
  return { appointmentId: toast.appointmentId, eventId: toast.eventId };
}

export function rememberUndo<T>(remembered: T | null, reported: T | null): T | null {
  return reported ?? remembered;
}
