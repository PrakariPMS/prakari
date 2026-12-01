const PRIMARY_OFFER_YEARS = 13;

type DateParts = { year: number; month: number; day: number };

function parts(text: string): DateParts | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text);
  if (match === null) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (!Number.isInteger(year) || month < 1 || month > 12 || day < 1 || day > 31) return null;
  return { year, month, day };
}

function youngerThan(birthDate: string | null, today: string, years: number): boolean {
  if (birthDate === null) return false;
  const birth = parts(birthDate);
  const now = parts(today);
  if (birth === null || now === null) return false;
  let age = now.year - birth.year;
  if (now.month < birth.month || (now.month === birth.month && now.day < birth.day)) age -= 1;
  return age < years;
}

export function offersPrimaryTeeth(
  birthDate: string | null,
  today: string,
  showPrimaryTeeth: boolean,
): boolean {
  return youngerThan(birthDate, today, PRIMARY_OFFER_YEARS) || showPrimaryTeeth;
}
