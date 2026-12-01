import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import {
  clockAt,
  clockSkewNotice,
  initials,
  localDateTime,
  minutesNowIn,
  minutesSince,
  noteServerNow,
  serverNow,
  shortDate,
  shortDayDate,
  todayIn,
  visitCardLabel,
  visitCardRange,
  visitRange,
  visitTimes,
  waitingText,
} from './time.ts';

const now = new Date('2026-11-03T20:00:00.000Z');

function minutesBefore(minutes: number): string {
  return new Date(now.getTime() - minutes * 60_000).toISOString();
}

describe('initials', () => {
  it('uses the first letter of the first word and the first letter of the last word', () => {
    assert.equal(initials('Front Desk'), 'FD');
    assert.equal(initials('Dr. Naomi Abernathy'), 'DA');
  });

  it('returns nothing when the name is blank', () => {
    assert.equal(initials(''), '');
    assert.equal(initials('   '), '');
  });
});

describe('waitingText', () => {
  it('formats zero elapsed minutes as 0m', () => {
    assert.equal(waitingText(minutesBefore(0), now), '0m');
  });

  it('formats under one minute as 0m', () => {
    assert.equal(waitingText(minutesBefore(0.5), now), '0m');
  });

  it('formats 59 minutes as 59m', () => {
    assert.equal(waitingText(minutesBefore(59), now), '59m');
  });

  it('formats 60 minutes as 1h 0m', () => {
    assert.equal(waitingText(minutesBefore(60), now), '1h 0m');
  });

  it('formats 125 minutes as 2h 5m', () => {
    assert.equal(waitingText(minutesBefore(125), now), '2h 5m');
  });

  it('formats a future arrived_at as 0m', () => {
    assert.equal(waitingText(minutesBefore(-4), now), '0m');
  });

  it('formats a missing arrived_at as 0m', () => {
    assert.equal(waitingText(null, now), '0m');
  });
});

describe('localDateTime', () => {
  it('shows a stored instant as the office date and time on the office day', () => {
    assert.equal(localDateTime('America/Los_Angeles', '2026-11-12T03:30:00.000Z'), '2026-11-11 19:30');
  });

  it('reads a space-separated stamp as UTC', () => {
    assert.equal(localDateTime('America/Chicago', '2026-11-03 20:15:00'), '2026-11-03 14:15');
  });

  it('shows midnight as 00 and not 24', () => {
    assert.equal(localDateTime('UTC', '2026-11-12T00:05:00.000Z'), '2026-11-12 00:05');
  });
});

describe('clockAt', () => {
  it('shows an instant as the office clock time', () => {
    assert.equal(clockAt('America/Chicago', '2026-11-03T20:15:00.000Z'), '2:15 PM');
  });
});

describe('shortDayDate', () => {
  it('keeps the weekday, because the front desk books by day of the week, while abbreviating to fit a narrow toolbar', () => {
    assert.equal(shortDayDate('2026-11-16'), 'Mon, Nov 16, 2026');
  });

  it('names the weekday of the calendar date, not of the viewer timezone', () => {
    assert.equal(shortDayDate('2027-01-01'), 'Fri, Jan 1, 2027');
    assert.equal(shortDayDate('2024-02-29'), 'Thu, Feb 29, 2024');
  });
});

describe('shortDate', () => {
  it('formats a calendar date with an abbreviated month and full year', () => {
    assert.equal(shortDate('2026-11-07'), 'Nov 7, 2026');
  });

  it('keeps leap days and year boundaries on their calendar day', () => {
    assert.equal(shortDate('2024-02-29'), 'Feb 29, 2024');
    assert.equal(shortDate('2027-01-01'), 'Jan 1, 2027');
    assert.equal(shortDate('2026-12-31'), 'Dec 31, 2026');
  });
});

const SERVER = '2026-11-04T02:00:00.000Z';
const LOCAL_TWO_DAYS_BEHIND = Date.parse('2026-11-02T02:00:00.000Z');

describe('serverNow', () => {
  it('moves the workstation clock by the offset read from the session', () => {
    noteServerNow(SERVER, LOCAL_TWO_DAYS_BEHIND);
    const later = LOCAL_TWO_DAYS_BEHIND + 90_000;
    assert.equal(serverNow(later).toISOString(), '2026-11-04T02:01:30.000Z');
  });

  it('replaces the offset on a later session read', () => {
    noteServerNow(SERVER, LOCAL_TWO_DAYS_BEHIND);
    noteServerNow('2026-11-04T02:00:00Z', Date.parse('2026-11-04T01:50:00Z'));
    assert.equal(serverNow(Date.parse('2026-11-04T01:50:00Z')).toISOString(), '2026-11-04T02:00:00.000Z');
    assert.equal(serverNow(Date.parse('2026-11-04T01:55:00Z')).toISOString(), '2026-11-04T02:05:00.000Z');
  });

  it('gives the office day and minutes from the server instant, not the workstation', () => {
    noteServerNow(SERVER, LOCAL_TWO_DAYS_BEHIND);
    const now = serverNow(LOCAL_TWO_DAYS_BEHIND);
    assert.equal(todayIn('America/Chicago', now), '2026-11-03');
    assert.equal(minutesNowIn('America/Chicago', now), 20 * 60);
    assert.equal(todayIn('America/Chicago', new Date(LOCAL_TWO_DAYS_BEHIND)), '2026-11-01');
  });
});

describe('clockSkewNotice', () => {
  const server = Date.parse(SERVER);

  it('stays silent at exactly five minutes either way', () => {
    noteServerNow(SERVER, server - 5 * 60_000);
    assert.equal(clockSkewNotice(), null);
    noteServerNow(SERVER, server + 5 * 60_000);
    assert.equal(clockSkewNotice(), null);
  });

  it('names the minutes once the offset is above five, whichever way the workstation is off', () => {
    noteServerNow(SERVER, server - 5 * 60_000 - 1000);
    assert.equal(clockSkewNotice(), "This computer's clock is off by 6 minutes.");
    noteServerNow(SERVER, server - 5 * 60_000 - 29_000);
    assert.equal(clockSkewNotice(), "This computer's clock is off by 6 minutes.");
    noteServerNow(SERVER, server + 12 * 60_000);
    assert.equal(clockSkewNotice(), "This computer's clock is off by 12 minutes.");
  });

  it('clears when a later session read finds the clock right', () => {
    noteServerNow(SERVER, server - 60 * 60_000);
    noteServerNow(SERVER, server);
    assert.equal(clockSkewNotice(), null);
  });
});

describe('visit length and range across midnight', () => {
  const ZONE = 'America/Chicago';

  it('counts minutes from midnight of a date, past 24 hours for a later day and below zero for an earlier one', () => {
    assert.equal(minutesSince('2026-11-11', '2026-11-11T09:05:00'), 545);
    assert.equal(minutesSince('2026-11-11', '2026-11-12T00:10:00'), 24 * 60 + 10);
    assert.equal(minutesSince('2026-11-11', '2026-11-13T01:00:00'), 2 * 24 * 60 + 60);
    assert.equal(minutesSince('2026-11-11', '2026-11-10T23:50:00'), -10);
    assert.equal(minutesSince('2026-02-28', '2026-03-01T00:30:00'), 24 * 60 + 30);
  });

  it('reads a same-day visit as its length and its range', () => {
    assert.deepEqual(visitTimes('2026-11-11T09:00:00', '2026-11-11T09:40:00', ZONE), {
      minutes: 40,
      range: '9:00–9:40 AM',
      cardRange: '9:00–9:40',
    });
  });

  it('reads a visit ending exactly at midnight as its real length, ending on the next day', () => {
    assert.deepEqual(visitTimes('2026-11-11T23:55:00', '2026-11-12T00:00:00', ZONE), {
      minutes: 5,
      range: '11:55 PM–12:00 AM (+1 day)',
      cardRange: '11:55–12:00',
    });
  });

  it('reads a visit crossing midnight by 25 minutes as 30 minutes', () => {
    assert.deepEqual(visitTimes('2026-11-11T23:55:00', '2026-11-12T00:25:00', ZONE), {
      minutes: 30,
      range: '11:55 PM–12:25 AM (+1 day)',
      cardRange: '11:55–12:25',
    });
  });

  it('reads a multi-hour visit by the hours between its start and end', () => {
    assert.equal(visitTimes('2026-11-11T08:15:00', '2026-11-11T11:45:00', ZONE).minutes, 210);
    assert.equal(visitTimes('2026-11-11T22:00:00', '2026-11-12T03:30:00', ZONE).minutes, 330);
  });

  it('counts a 23-hour local day by the clock on the wall, not the time of day', () => {
    assert.equal(visitTimes('2026-03-07T23:30:00', '2026-03-08T03:30:00', ZONE).minutes, 180);
  });

  it('counts a 25-hour local day by the clock on the wall, not the time of day', () => {
    assert.equal(visitTimes('2026-10-31T23:30:00', '2026-11-01T02:30:00', ZONE).minutes, 240);
  });

  it('says the day change in words in the card label and not at all for a same-day visit', () => {
    assert.equal(visitCardLabel('2026-11-11T23:40:00', '2026-11-12T00:10:00'), '11:40–12:10 (+1 day)');
    assert.equal(visitCardLabel('2026-11-11T22:00:00', '2026-11-13T03:00:00'), '10:00–3:00 (+2 days)');
    assert.equal(visitCardLabel('2026-11-11T08:00:00', '2026-11-11T09:15:00'), '8:00–9:15');
  });

  it('shows the true end on a card with no mark, as long as any other range', () => {
    assert.equal(visitCardRange('2026-11-11T22:00:00', '2026-11-13T03:00:00'), '10:00–3:00');
    assert.equal(visitCardRange('2026-11-11T23:40:00', '2026-11-12T00:10:00').length, '11:20–12:00'.length);
  });

  it('gives a range alone without a zone', () => {
    assert.equal(visitRange('2026-11-11T23:55:00', '2026-11-12T00:25:00'), '11:55 PM–12:25 AM (+1 day)');
    assert.equal(visitRange('2026-11-11T13:30:00', '2026-11-11T14:30:00'), '1:30–2:30 PM');
  });
});
