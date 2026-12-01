export const OFFICE_TIMEZONE = 'America/Chicago';

export function pinnedEnv(env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  return { ...env, TZ: OFFICE_TIMEZONE };
}
