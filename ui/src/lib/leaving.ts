let leaving = false;

export function startLeaving(): void {
  leaving = true;
}

export function isLeaving(): boolean {
  return leaving;
}
