import type { CoreCommand } from './quickLine';

export function completionConfirm(
  commands: CoreCommand[],
  codes: { id: string; code: string }[],
  provider: string,
): string {
  return commands
    .flatMap((command) => {
      if (command.command !== 'complete_procedure') return [];
      const code =
        codes.find((item) => item.id === command.input.procedure_code_id)?.code ??
        command.input.procedure_code_id;
      const tooth = command.input.target.tooth;
      const where = tooth ? `#${tooth}` : 'the chart';
      return [`Mark ${code} on ${where} completed today by ${provider}? This posts the procedure.`];
    })
    .join(' ');
}
