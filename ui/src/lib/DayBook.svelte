<script lang="ts">
  import { noChartText } from './chart/noChart';
  import { failureText } from './failureText';
  import { needsPermission } from './labels';
  import { formatCents } from './menu/ledger';
  import { WaitlistPolicyStopped, runCollectDeposit } from './menu/waitlistPolicy';
  import { sentLabDueOn, visitStartClock } from './visitDetail';
  import { untrack } from 'svelte';
  import { newIdempotencyKey } from './idempotency';
  import {
    ApiError,
    type ApiFailure,
    isUnreadableAnswer,
    bookAppointment,
    bookingHistory,
    bookingOpenings,
    bookingProviders,
    bookablePlanItems,
    cancelAppointment,
    closeOfficeDay,
    collectAppointmentDeposit,
    checkMove,
    checkOut,
    confirmAppointment,
    convertLabCaseToTryIn,
    findOpenings,
    leaveMessage,
    listAppointmentTypes,
    listOffices,
    markArrived,
    markNoShow,
    openBreakGlass,
    readCancelledVisits,
    readClosurePreview,
    readDayBook,
    readGapCandidates,
    readMonthOpenings,
    readPatientReliability,
    readShortNotice,
    rebookAppointment,
    recordLabCasePatientContact,
    rescheduleAppointment,
    readPermissions,
    readSession,
    seatPatient,
    shiftProviderDay,
    undoAppointmentEvent,
  } from './api/api';
  import type {
    AppointmentPayload,
    BookAppointmentRequest,
    CancelledVisitPayload,
    DayBookPayload,
    FlowEventPayload,
    GapCandidatePayload,
    MonthOpeningsPayload,
    OfficePayload,
    PermissionsPayload,
    ShortNoticePayload,
  } from './api/types';
  import { moveRequest } from './drag';
  import Grid, { type Density, type EmptyGap, type MoveTarget, type OpeningGap } from './Grid.svelte';
  import { visibleAppointments } from './layout';
  import {
    openingLength,
    rescheduledMessage,
    BookingRefused,
    rebookPlacement,
    bookableItemLabel,
    runBookAppointment,
    runBookFromPlan,
    runBookNextRecall,
    runRebook,
    runReschedule,
    typeOptions,
    visitPlacement,
    type BookedVisit,
    type OpeningSearch,
    type RebookVisit,
  } from './menu/booking';
  import { runCancelAppointment } from './menu/cancel';
  import { closedSummary, runCloseDay } from './menu/closeDay';
  import { runLabPatientContact, runLabTryIn } from './menu/labCase';
  import { runShiftDay, shiftedSummary } from './menu/shiftDay';
  import type { ReviewCounts } from './menu/breakglass';
  import type { ExceptionsBadgeCounts } from './menu/exceptions';
  import { MenuCancel, menu as commandMenu } from './menu/controller';
  import { patientFromVisit, UNNAMED_PATIENT_LABEL, type ScheduleIntent } from './menu/currentPatient';
  import { BREAK_GLASS_RUN, groupKeybindings, permissionsForPatient, reasonChoices, spanLabel, stepVisit } from './menu/model';
  import type { CurrentPatient, FoundVisit, SelectOption } from './menu/model';
  import type { MenuContext } from './menu/model';
  import { fieldKind, screenKeyClaimed } from './menu/fields';
  import type { MenuContribution } from './menu/shell';
  import {
    appointmentNotice,
    cardUndoEvent,
    refusalText,
    shownConflict,
    type AppointmentAction,
  } from './menu/appointment';
  import { scheduleHotkeys, scheduleRegistry, scheduleRun } from './menu/registry';
  import { FIND_OPENING_CAP, FIND_PATIENT_CAP, toolbarMenuCap } from './toolbarCaps';
  import { onApplePlatform, undoAriaShortcut, undoKeyLabel, undoRequested } from './undoKey';
  import { footerActions } from './visitTrack';
  import { appointmentUndoOf, rememberUndo, type AppointmentUndo } from './lastUndo';
  import {
    attentionLabel,
    attentionOptions,
    attentionQueues,
    dimmedIds,
    type AttentionQueue,
  } from './attention';
  import {
    asapRows as foundVisits,
    chooseOptions,
    NOTHING_TO_DO,
    rowActions,
    visitChoice,
  } from './unscheduled';
  import DateJumpPopover from './DateJumpPopover.svelte';
  import Rail from './Rail.svelte';
  import Recall from './Recall.svelte';
  import type { RecallView } from './recall';
  import { officeFor, useShellState, type DirectPermission } from './shellState';
  import SidePanel from './SidePanel.svelte';
  import WeekView from './WeekView.svelte';
  import {
    loadPrefs,
    savePrefs,
    visibleWeek,
    weekDates,
    type ScheduleSpan,
    type ScheduleView,
    type WeekDay,
  } from './views';
  import { shiftMonth } from './month';
  import {
    digitKeyIndex,
    isNameFilterChar,
    matchingAppointmentIds,
    stepColumnIndex,
  } from './scheduleJump';
  import { clockAt, displayName, initials, longDate, longRange, minutesNowIn, serverNow, shiftDate, shortDayDate, todayIn, visitRange } from './time';

  export type SchedulePlace = {
    officeId: string;
    date: string;
    selectedId: string | null;
  };

  type Props = {
    onmenu: (contribution: MenuContribution | null) => void;
    menuOpen: boolean;
    onsignedout: () => void;
    onopenchart: (chartId: string) => void;
    onshowledger: (patient: CurrentPatient) => void;
    ongoodfaith: (visit: AppointmentPayload) => void;
    onscancard: (visit: AppointmentPayload) => void;
    reviewCounts: ReviewCounts;
    onshowreviews: () => void;
    exceptionBadge?: ExceptionsBadgeCounts | null;
    onshowexceptions?: () => void;
    recallFirst: boolean;
    intent: ScheduleIntent | null;
    onintentdone: () => void;
    placedVisit: { stamp: number; appointmentId: string; date: string } | null;
    recallStamp: number;
    formsStamp: number;
    onresubmitpredetermination?: () => void;
    onshowgoals?: () => void;
    initialPlace?: SchedulePlace | null;
    onplace?: (place: SchedulePlace) => void;
  };

  let { onsignedout, onopenchart, onshowledger, ongoodfaith, onscancard, onshowreviews, reviewCounts, exceptionBadge = null, onshowexceptions = undefined, onmenu, menuOpen, recallFirst, intent, onintentdone, placedVisit, recallStamp, formsStamp, onresubmitpredetermination, onshowgoals = undefined, initialPlace = null, onplace = undefined }: Props = $props();

  let seenPlacedStamp = untrack(() => placedVisit?.stamp ?? 0);
  let seenRecallStamp = untrack(() => recallStamp);
  let seenFormsStamp = untrack(() => formsStamp);

  $effect(() => {
    const placed = placedVisit;
    if (placed === null || placed.stamp === seenPlacedStamp) return;
    seenPlacedStamp = placed.stamp;
    untrack(() => {
      pendingSelection = placed.appointmentId;
      recallRefresh += 1;
      if (date === placed.date) reload += 1;
      else date = placed.date;
    });
  });

  $effect(() => {
    const nextStamp = recallStamp;
    if (nextStamp === seenRecallStamp) return;
    seenRecallStamp = nextStamp;
    untrack(() => {
      recallRefresh += 1;
    });
  });

  $effect(() => {
    const nextStamp = formsStamp;
    if (nextStamp === seenFormsStamp) return;
    seenFormsStamp = nextStamp;
    untrack(() => {
      if (book !== null) {
        if (selectedId !== null && pendingSelection === null) pendingSelection = selectedId;
        reload += 1;
      }
    });
  });

  const shellState = useShellState();
  const privacy = $derived(shellState.privacy());
  const currentPatient = $derived(shellState.current());

  let offices = $state<OfficePayload[]>([]);
  let officeId = $state('');
  let date = $state('');
  let book = $state<DayBookPayload | null>(null);
  let failure = $state('');
  let staleBook = $state<{ officeId: string; date: string } | null>(null);
  let loading = $state(false);
  let density = $state<Density>('comfortable');
  let view = $state<ScheduleView>('operatory');
  let span = $state<ScheduleSpan>('day');
  let userId = $state('');
  let userName = $state('');
  let accountOpen = $state(false);
  let datePickerOpen = $state(false);
  let dateLabelButton: HTMLButtonElement | undefined = $state();
  let closedDates = $state<string[]>([]);

  function closeDatePicker(restoreFocus = false) {
    datePickerOpen = false;
    if (restoreFocus) dateLabelButton?.focus();
  }

  function toggleDatePicker() {
    if (datePickerOpen) {
      closeDatePicker(false);
      return;
    }
    if (date === '') return;
    accountOpen = false;
    if (gapFill !== null) {
      gapFillToken += 1;
      gapFill = null;
    }
    datePickerOpen = true;
  }

  function selectScheduleDate(nextDate: string) {
    date = nextDate;
    datePickerOpen = false;
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  }
  let monthOpenings = $state<MonthOpeningsPayload | null>(null);
  let monthRefresh = $state(0);
  type GapFillState = {
    token: number;
    officeId: string;
    date: string;
    operatoryId: string;
    operatoryName: string;
    from: number;
    to: number;
    startsLocal: string;
    durationMinutes: number;
    loading: boolean;
    filling: boolean;
    error: string;
    candidates: GapCandidatePayload[];
  };
  let gapFill = $state<GapFillState | null>(null);
  let gapFillToken = 0;
  let week = $state<WeekDay[]>([]);
  let weekLoading = $state(false);
  let selectedId = $state<string | null>(null);
  let clock = $state(serverNow());
  let reload = $state(0);
  let recallOpen = $state(false);
  let recall = $state<ReturnType<typeof Recall> | null>(null);
  let grid = $state<ReturnType<typeof Grid> | null>(null);
  let recallBookable = $state<boolean | null>(null);
  let recallView = $state<RecallView>('due');
  let recallRefresh = $state(0);
  let attention = $state<AttentionQueue | null>(null);
  let cancelledRows = $state<CancelledVisitPayload[]>([]);
  let asapRows = $state<ShortNoticePayload[]>([]);
  const LEDGER_PERMISSION = 'money.view_ledger';
  const BOOK_LOAD_FAILURE = 'The day book could not be loaded.';
  const BOOK_STALE_FAILURE =
    'Could not refresh the schedule. What is shown may be out of date.';
  const UNDO_CONFIRMATION = 'Undone.';
  const SCHEDULE_WITHHELD =
    'Your account does not have schedule access, so no schedule is shown. Open the menu to see what is available.';
  const HOME_HEADING = 'Available actions';
  const ALWAYS_OFFERED = new Set(['help', 'signout', 'setup.second_factor']);
  const NO_SCREEN_PERMISSIONS: ReadonlyArray<readonly [DirectPermission, string]> = [
    ['setup.office', 'Office setup is not available in the browser.'],
  ];
  let held = $state<string[]>([]);
  let permissionsRead = $state(false);
  let permissionsFailed = $state(false);
  let permissionsReloading = $state(false);
  let heldAnywhere = $state<string[]>([]);
  let heldAnywhereRead = $state(false);
  let officesRead = $state(false);
  let holders = $state<{ [permission: string]: string[] }>({});
  let breakGlassGrants = $state<string[]>([]);
  let breakGlassReasons = $state<string[]>([]);
  let breakGlassPatients = $state<string[]>([]);
  let canBreakGlass = $state(false);
  let pendingSelection: string | null = null;
  let acting = $state(false);
  let settling = $state(false);
  let appointmentToast = $state<{
    text: string;
    body: ApiFailure | null;
    status?: number;
    appointmentId: string | null;
    eventId: string | null;
    ledgerPatient?: CurrentPatient | null;
  } | null>(null);
  const undoKey = undoKeyLabel(onApplePlatform());
  const undoShortcut = undoAriaShortcut(onApplePlatform());
  let lastUndo = $state<AppointmentUndo | null>(null);
  const toastText = $derived(
    appointmentToast == null
      ? ''
      : appointmentToast.body
        ? refusalText(appointmentToast.body, privacy, appointmentToast.status)
        : appointmentToast.text,
  );
  const toastShowId = $derived(
    appointmentToast?.body != null && 'conflicts' in appointmentToast.body
      ? shownConflict(appointmentToast.body.conflicts, { officeId, date })
      : null,
  );
  const toastLedger = $derived(appointmentToast?.ledgerPatient ?? null);
  let booking = false;
  let openingMinutes = $state<number | null>(null);
  let openingGaps = $state<OpeningGap[]>([]);

  const visibleCards = $derived(book === null ? [] : visibleAppointments(book));
  const queues = $derived(attentionQueues(visibleCards));
  let nameFilter = $state('');
  let nameMatchIndex = $state(0);
  let jumpColumn = $state<number | null>(null);

  const nameMatches = $derived(
    nameFilter === '' ? [] : matchingAppointmentIds(visibleCards, nameFilter, privacy),
  );
  const matchedIds = $derived(new Set(nameMatches));
  const activeMatchId = $derived(
    nameMatches.length > 0 ? nameMatches[Math.min(nameMatchIndex, nameMatches.length - 1)] : null,
  );
  const dimmed = $derived.by(() => {
    const base = dimmedIds(visibleCards, attention);
    if (nameFilter === '') return base;
    const combined = new Set(base);
    for (const card of visibleCards) {
      if (!matchedIds.has(card.appointment_id)) combined.add(card.appointment_id);
    }
    return combined;
  });

  $effect(() => {
    void date;
    void officeId;
    void span;
    void view;
    nameFilter = '';
    nameMatchIndex = 0;
    jumpColumn = null;
  });

  const office = $derived(offices.find((entry) => entry.id === officeId) ?? null);
  $effect(() => {
    if (office !== null) shellState.setOfficeId(office.id);
  });

  const today = $derived(office ? todayIn(office.timezone, clock) : '');
  const isToday = $derived(date !== '' && date === today);
  const nowMinutes = $derived(isToday && office ? minutesNowIn(office.timezone, clock) : null);
  const selected = $derived(
    book?.appointments.find((card) => card.appointment_id === selectedId) ?? null,
  );
  const selectedChair = $derived(book?.operatories.find((entry) => entry.id === selected?.operatory_id)?.name ?? null);
  const selectedFooter = $derived(footerActions(selected?.allowed_actions ?? [], selectedChair));
  const menuCap = $derived(toolbarMenuCap(onApplePlatform()));
  const accountInitials = $derived(initials(userName));
  const selectedUndo = $derived(cardUndoEvent(selected?.undo));
  const showCardUndo = $derived(selectedUndo !== null && appointmentToast?.eventId !== selectedUndo);

  const bookIsStale = $derived(
    span === 'day' &&
      book !== null &&
      book.office_id === officeId && book.date === date &&
      staleBook !== null &&
      staleBook.officeId === officeId &&
      staleBook.date === date,
  );
  const noticeMessage = $derived(failure !== '' ? failure : bookIsStale ? BOOK_STALE_FAILURE : '');

  function acceptBook(payload: DayBookPayload) {
    book = payload;
    if (staleBook !== null && staleBook.officeId === payload.office_id && staleBook.date === payload.date) {
      staleBook = null;
    }
  }

  function handle(error: unknown) {
    if (error instanceof ApiError && error.status === 401) {
      onsignedout();
      return;
    }
    failure = BOOK_LOAD_FAILURE;
  }

  $effect(() => {
    if (recallFirst) recallOpen = true;
  });

  $effect(() => {
    const ticker = setInterval(() => (clock = serverNow()), 30_000);
    return () => clearInterval(ticker);
  });

  $effect(() => {
    let current = true;
    readSession()
      .then((session) => {
        if (!current) return;
        const prefs = loadPrefs(session.user_id);
        view = prefs.view;
        span = prefs.span;
        userId = session.user_id;
        userName = session.user_name;
        clock = serverNow();
      })
      .catch(() => undefined);
    return () => {
      current = false;
    };
  });

  $effect(() => {
    const id = userId;
    const prefs = { view, span };
    if (id !== '') savePrefs(id, prefs);
  });

  const weekKey = $derived(span === 'week' && date !== '' ? weekDates(date).join(',') : '');
  const shownMonth = $derived(date.length >= 7 ? date.slice(0, 7) : '');

  const scheduleHeld = $derived(shellState.holds('schedule.view'));

  function scheduleReadsAllowed(): boolean {
    return scheduleHeld;
  }

  const canRecordContact = $derived(
    ['patient.edit', 'schedule.view'].every((permission) => held.includes(permission) || heldAnywhere.includes(permission)),
  );
  const scheduleWithheld = $derived(!scheduleHeld);
  const permissionsSettled = $derived(permissionsRead && heldAnywhereRead);
  const offeredItems = $derived(scheduleWithheld && permissionsSettled ? commandMenu.offeredRows() : []);
  const offeredGroups = $derived(groupKeybindings(offeredItems));
  const noScreenNote = $derived.by(() => {
    if (!scheduleWithheld || !permissionsSettled) return null;
    if (!offeredItems.every((item) => ALWAYS_OFFERED.has(item.id))) return null;
    const heldOnly = NO_SCREEN_PERMISSIONS.find(([permission]) => shellState.holds(permission));
    if (heldOnly === undefined) return null;
    return heldOnly[1];
  });

  const inFlightDayBooks = new Map<string, Promise<DayBookPayload>>();
  let loadedBookReload = -1;

  function fetchDayBook(wantedOffice: string, day: string): Promise<DayBookPayload> {
    const key = `${wantedOffice}\0${day}`;
    const pending = inFlightDayBooks.get(key);
    if (pending !== undefined) return pending;
    const promise = readDayBook(wantedOffice, day).finally(() => {
      if (inFlightDayBooks.get(key) === promise) inFlightDayBooks.delete(key);
    });
    inFlightDayBooks.set(key, promise);
    return promise;
  }

  $effect(() => {
    const wantedOffice = officeId;
    const dates = weekKey === '' ? [] : weekKey.split(',');
    const currentReload = reload;
    if (!scheduleReadsAllowed() || !wantedOffice || dates.length === 0) return;
    let current = true;
    weekLoading = true;
    const cachedBook = untrack(() => book);
    const stale = untrack(() => staleBook);
    Promise.all(
      dates.map((day) =>
        cachedBook !== null &&
        loadedBookReload === currentReload &&
        cachedBook.office_id === wantedOffice &&
        cachedBook.date === day &&
        !(stale !== null && stale.officeId === wantedOffice && stale.date === day)
          ? Promise.resolve(cachedBook)
          : fetchDayBook(wantedOffice, day),
      ),
    )
      .then((books) => {
        if (current) week = visibleWeek(books);
      })
      .catch((error) => {
        if (current) handle(error);
      })
      .finally(() => {
        if (current) weekLoading = false;
      });
    return () => {
      current = false;
    };
  });

  $effect(() => {
    let current = true;
    listOffices()
      .then((list) => {
        if (!current) return;
        offices = list;
        officesRead = true;
        if (list.length > 0) {
          const restoredOffice = initialPlace !== null ? list.find((o) => o.id === initialPlace.officeId) : undefined;
          const initial = restoredOffice ?? officeFor(list, shellState.officeId());
          if (initial !== undefined) {
            officeId = initial.id;
            date =
              initialPlace !== null && initialPlace.date !== ''
                ? initialPlace.date
                : todayIn(initial.timezone, serverNow());
            if (initialPlace !== null && initialPlace.selectedId !== null) {
              pendingSelection = initialPlace.selectedId;
            }
          }
        }
      })
      .catch((error) => {
        officesRead = true;
        handle(error);
      });
    return () => {
      current = false;
    };
  });

  $effect(() => {
    const wantedOffice = officeId;
    const wantedDate = date;
    const currentReload = reload;
    if (!wantedOffice || !wantedDate || !scheduleReadsAllowed()) return;
    let current = true;
    loading = true;
    failure = '';
    fetchDayBook(wantedOffice, wantedDate)
      .then((payload) => {
        if (!current) return;
        loadedBookReload = currentReload;
        acceptBook(payload);
        const closed = payload.open_hours === null;
        const known = closedDates.includes(payload.date);
        if (closed && !known) closedDates = [...closedDates, payload.date];
        if (!closed && known) closedDates = closedDates.filter((entry) => entry !== payload.date);
        const keep = pendingSelection;
        pendingSelection = null;
        selectedId =
          keep !== null && payload.appointments.some((entry) => entry.appointment_id === keep)
            ? keep
            : null;
      })
      .catch((error) => {
        if (current) handle(error);
      })
      .finally(() => {
        if (current) loading = false;
      });
    return () => {
      current = false;
    };
  });

  $effect(() => {
    void book;
    if (!scheduleReadsAllowed()) return;
    let current = true;
    Promise.all([readCancelledVisits(), readShortNotice()])
      .then(([cancelled, asap]) => {
        if (!current) return;
        cancelledRows = cancelled;
        asapRows = asap;
      })
      .catch((error: unknown) => {
        if (!current) return;
        cancelledRows = [];
        asapRows = [];
        if (error instanceof ApiError && error.status === 401) onsignedout();
      });
    return () => {
      current = false;
    };
  });

  $effect(() => {
    const wantedOffice = officeId;
    const wantedMonth = shownMonth;
    void reload;
    void monthRefresh;
    if (!wantedOffice || !wantedMonth || !scheduleReadsAllowed()) {
      monthOpenings = null;
      return;
    }
    let current = true;
    readMonthOpenings(wantedOffice, wantedMonth)
      .then((payload) => {
        if (!current) return;
        monthOpenings = payload;
      })
      .catch((error: unknown) => {
        if (!current) return;
        if (error instanceof ApiError && error.status === 401) {
          onsignedout();
          return;
        }
        monthOpenings = null;
      });
    return () => {
      current = false;
    };
  });

  $effect(() => {
    void officeId;
    datePickerOpen = false;
  });

  $effect(() => {
    if (commandMenu.isOpen() || shellState.locked()) {
      datePickerOpen = false;
    }
  });

  $effect(() => {
    void officeId;
    void date;
    void span;
    void view;
    untrack(() => {
      if (gapFill !== null) {
        gapFillToken += 1;
        gapFill = null;
      }
    });
  });

  $effect(() => {
    const minutes = openingMinutes;
    const wantedOffice = officeId;
    const wantedDate = date;
    if (minutes === null || wantedOffice === '' || wantedDate === '' || !scheduleReadsAllowed()) {
      openingGaps = [];
      return;
    }
    let current = true;
    findOpenings(wantedOffice, wantedDate, minutes)
      .then((rows) => {
        if (!current) return;
        openingGaps = rows
          .filter((row) => row.resource.kind === 'operatory')
          .map((row) => ({
            operatoryId: row.resource.id,
            startsLocal: row.starts_local,
            endsLocal: row.ends_local,
          }));
      })
      .catch((error: unknown) => {
        if (!current) return;
        openingGaps = [];
        if (openingMinutes === minutes) openingMinutes = null;
        noteFailure(error);
      });
    return () => {
      current = false;
    };
  });

  function applyPermissions(payload: PermissionsPayload) {
    permissionsRead = true;
    held = payload.held;
    holders = payload.holders;
    breakGlassGrants = payload.break_glass_grants;
    breakGlassReasons = payload.break_glass_reasons;
    breakGlassPatients = payload.break_glass_patients;
    canBreakGlass = payload.can_break_glass;
  }

  async function reloadPermissions(): Promise<void> {
    const wantedOffice = officeId;
    if (!wantedOffice) return;
    permissionsReloading = true;
    try {
      const payload = await readPermissions(wantedOffice);
      if (wantedOffice !== officeId) return;
      applyPermissions(payload);
    } finally {
      permissionsReloading = false;
    }
  }

  const inFlightPermissions = new Map<string, Promise<PermissionsPayload>>();

  function fetchOfficePermissions(id: string): Promise<PermissionsPayload> {
    const pending = inFlightPermissions.get(id);
    if (pending !== undefined) return pending;
    const promise = readPermissions(id).finally(() => {
      if (inFlightPermissions.get(id) === promise) inFlightPermissions.delete(id);
    });
    inFlightPermissions.set(id, promise);
    return promise;
  }

  $effect(() => {
    const wantedOffice = officeId;
    if (!wantedOffice) return;
    let current = true;
    permissionsRead = false;
    permissionsFailed = false;
    held = [];
    holders = {};
    breakGlassGrants = [];
    breakGlassReasons = [];
    breakGlassPatients = [];
    canBreakGlass = false;
    fetchOfficePermissions(wantedOffice)
      .then((payload) => {
        if (!current) return;
        applyPermissions(payload);
      })
      .catch((error) => {
        if (!current) return;
        permissionsFailed = true;
        if (error instanceof ApiError && error.status === 401) onsignedout();
      });
    return () => {
      current = false;
    };
  });

  $effect(() => {
    const listed = offices;
    if (listed.length === 0) return;
    let current = true;
    heldAnywhereRead = false;
    Promise.all(
      listed.map((entry) =>
        fetchOfficePermissions(entry.id).then(
          (payload) => payload.held,
          (error: unknown) => {
            if (error instanceof ApiError && error.status === 401) throw error;
            return [] as string[];
          },
        ),
      ),
    )
      .then((lists) => {
        if (current) heldAnywhere = [...new Set(lists.flat())];
      })
      .catch(() => {
        if (current) onsignedout();
      })
      .finally(() => {
        if (current) heldAnywhereRead = true;
      });
    return () => {
      current = false;
    };
  });

  function screenLoading(): boolean {
    if (officeId === '') return !officesRead;
    const permissionsPending = permissionsReloading || !(permissionsRead || permissionsFailed);
    return loading || weekLoading || permissionsPending || !heldAnywhereRead || settling;
  }

  function currentCtx(): MenuContext {
    const patientId = currentPatient?.patientId ?? null;
    return {
      permissions: permissionsForPatient(
        [...new Set([...held, ...heldAnywhere])],
        breakGlassGrants,
        breakGlassPatients,
        patientId,
      ),
      officePermissions: permissionsForPatient(held, breakGlassGrants, breakGlassPatients, patientId),
      breakGlassGrants,
      canBreakGlass,
      holders,
      screen: scheduleWithheld ? 'home' : 'schedule',
      selection: selectedId,
      density,
      view,
      span,
      date,
      today,
      allowedActions: selected?.allowed_actions ?? [],
      labActions: selected?.lab?.allowed_actions ?? [],
      visitTyped: selected ? selected.appointment_type !== null : undefined,
      visitDepositPending: selected?.deposit?.allowed_actions.includes('collect') === true,
      openingMinutes,
      attention,
      undoAvailable: lastUndo !== null,
      recallOpen,
      recallView,
      recallBookable: recallOpen ? recallBookable : null,
      patientName: selected ? displayName(selected.patient_name, privacy) : '',
      visitTime: selected && book ? visitRange(selected.starts_local, selected.ends_local) : '',
      visits:
        book === null
          ? []
          : visibleAppointments(book).map((card) => ({
              id: card.appointment_id,
              starts: card.starts_local,
            })),
    };
  }

  const appointmentCalls: Record<Exclude<AppointmentAction, 'cancel'>, (id: string) => Promise<FlowEventPayload>> = {
    confirm: confirmAppointment,
    left_message: leaveMessage,
    arrive: markArrived,
    seat: seatPatient,
    check_out: checkOut,
    no_show: markNoShow,
  };

  function noteFailure(error: unknown) {
    if (error instanceof ApiError && error.status === 401) {
      onsignedout();
      return;
    }
    if (error instanceof BookingRefused) {
      appointmentToast = { text: error.message, body: null, appointmentId: null, eventId: null };
      return;
    }
    if (error instanceof ApiError) {
      appointmentToast = { text: '', body: error.body, status: error.status, appointmentId: null, eventId: null };
      return;
    }
    appointmentToast = { text: failureText(error), body: null, appointmentId: null, eventId: null };
  }

  function showConflictCard() {
    const id = toastShowId;
    if (id === null) return;
    selectedId = id;
  }

  async function refreshBook(): Promise<boolean> {
    const wantedOffice = officeId;
    const wantedDate = date;
    if (!wantedOffice || !wantedDate || !scheduleReadsAllowed()) return true;
    try {
      const payload = await readDayBook(wantedOffice, wantedDate);
      if (wantedOffice !== officeId || wantedDate !== date) return true;
      acceptBook(payload);
      monthRefresh += 1;
      return true;
    } catch {
      if (wantedOffice === officeId && wantedDate === date) {
        staleBook = { officeId: wantedOffice, date: wantedDate };
      }
      return false;
    }
  }

  async function runAppointment(action: Exclude<AppointmentAction, 'cancel'>, ctx: MenuContext): Promise<void> {
    const appointmentId = ctx.selection;
    if (appointmentId == null || appointmentId === '' || acting) return;
    acting = true;
    settling = true;
    try {
      const result = await appointmentCalls[action](appointmentId);
      appointmentToast = {
        text: appointmentNotice(action, ctx.patientName ?? '', ctx.visitTime ?? ''),
        body: null,
        appointmentId,
        eventId: result.event_id,
        ledgerPatient: action === 'check_out' && held.includes(LEDGER_PERMISSION) ? (ctx.current ?? null) : null,
      };
      await refreshBook();
    } catch (error) {
      noteFailure(error);
    } finally {
      acting = false;
      settling = false;
    }
  }

  async function startTryIn(card: AppointmentPayload): Promise<void> {
    const lab = card.lab;
    if (lab === null || acting || booking) return;
    acting = true;
    try {
      const text = await runLabTryIn({
        menu: commandMenu,
        visitTime: visitStartClock(card.starts_local),
        itemsText: lab.items_text,
        convert: async () => {
          settling = true;
          await convertLabCaseToTryIn(lab.lab_case_id, {
            idempotency_key: newIdempotencyKey(),
            appointment_id: card.appointment_id,
          });
        },
      });
      appointmentToast = {
        text,
        body: null,
        appointmentId: null,
        eventId: null,
        ledgerPatient: null,
      };
      await refreshBook();
    } catch (error) {
      if (error instanceof MenuCancel) return;
      noteFailure(error);
    } finally {
      acting = false;
      settling = false;
    }
  }

  async function startLabContact(card: AppointmentPayload): Promise<void> {
    const lab = card.lab;
    if (lab === null || acting || booking) return;
    acting = true;
    try {
      const text = await runLabPatientContact({
        menu: commandMenu,
        patientName: displayName(card.patient_name, privacy),
        record: async (outcome) => {
          settling = true;
          await recordLabCasePatientContact(lab.lab_case_id, {
            idempotency_key: newIdempotencyKey(),
            appointment_id: card.appointment_id,
            outcome,
          });
        },
      });
      appointmentToast = {
        text,
        body: null,
        appointmentId: null,
        eventId: null,
        ledgerPatient: null,
      };
    } catch (error) {
      if (error instanceof MenuCancel) return;
      noteFailure(error);
    } finally {
      acting = false;
      settling = false;
    }
  }

  async function startCancel(ctx: MenuContext): Promise<void> {
    const card = selected;
    const shownBook = book;
    const appointmentId = ctx.selection;
    if (
      card == null ||
      shownBook == null ||
      appointmentId == null ||
      appointmentId === '' ||
      card.appointment_id !== appointmentId ||
      acting ||
      booking
    ) {
      return;
    }
    await cancelVisit(card, shownBook, ctx.patientName, ctx.visitTime);
  }

  async function cancelVisit(
    card: AppointmentPayload,
    shownBook: DayBookPayload,
    shownPatientName: string | undefined,
    shownVisitTime: string | undefined,
  ): Promise<boolean> {
    if (acting || booking) return false;
    const appointmentId = card.appointment_id;
    const visitOffice = shownBook.office_id;
    const patientName = shownPatientName ?? displayName(card.patient_name, privacy);
    const visitTime = shownVisitTime ?? visitRange(card.starts_local, card.ends_local);
    const placed = rebookPlacement(
      {
        appointment_id: card.appointment_id,
        patient_id: card.patient_id,
        patient_name: card.patient_name,
        appointment_type_id: card.appointment_type?.id ?? null,
        starts_local: card.starts_local,
        ends_local: card.ends_local,
      },
      shownBook.timezone,
    );
    const officePermissions = [...held];
    acting = true;
    booking = true;
    try {
      const cancelled = await runCancelAppointment({
        patientName,
        visitTime,
        appointmentTypeId: placed === null || today === '' ? null : placed.appointmentTypeId,
        officePermissions,
        menu: commandMenu,
        cancel: async (reason) => {
          settling = true;
          return cancelAppointment(appointmentId, reason ?? undefined);
        },
        onCancelled: async (result) => {
          const parts = [appointmentNotice('cancel', patientName, visitTime)];
          if (result.late_cancel_fee_cents !== null) {
            parts.push(`${formatCents(result.late_cancel_fee_cents)} late cancellation fee posted`);
          }
          if (result.waitlist_offers_created > 0) {
            const noun = result.waitlist_offers_created === 1 ? 'match' : 'matches';
            parts.push(`${result.waitlist_offers_created} waitlist ${noun} ready (g l)`);
          }
          appointmentToast = {
            text: parts.join(' · '),
            body: null,
            appointmentId,
            eventId: result.event_id,
            ledgerPatient: null,
          };
          recallRefresh += 1;
          await refreshBook();
          settling = false;
        },
        rebook: async () => {
          if (placed === null || today === '') return;
          await runRebookFor(placed, visitOffice);
        },
      });
      return cancelled !== null;
    } catch (error) {
      noteFailure(error);
      return false;
    } finally {
      acting = false;
      booking = false;
      settling = false;
    }
  }

  async function undoRecorded(appointmentId: string, eventId: string): Promise<void> {
    if (acting) return;
    acting = true;
    settling = true;
    try {
      await undoAppointmentEvent(appointmentId, eventId);
      appointmentToast = null;
      recallRefresh += 1;
      if (!(await refreshBook())) {
        appointmentToast = {
          text: UNDO_CONFIRMATION,
          body: null,
          appointmentId: null,
          eventId: null,
        };
      }
    } catch (error) {
      noteFailure(error);
    } finally {
      acting = false;
      settling = false;
    }
  }

  function undoToast() {
    const current = appointmentToast;
    if (current?.appointmentId == null || current.eventId == null) return;
    void undoRecorded(current.appointmentId, current.eventId);
  }

  function undoLast() {
    if (lastUndo === null) return;
    void undoRecorded(lastUndo.appointmentId, lastUndo.eventId);
  }

  $effect(() => {
    const reported = appointmentUndoOf(appointmentToast);
    untrack(() => (lastUndo = rememberUndo(lastUndo, reported)));
  });

  function undoSelected() {
    const eventId = cardUndoEvent(selected?.undo);
    if (selected == null || eventId == null) return;
    void undoRecorded(selected.appointment_id, eventId);
  }

  function placementOf(card: AppointmentPayload) {
    if (book === null) return null;
    return visitPlacement(
      {
        appointmentId: card.appointment_id,
        patientId: card.patient_id,
        patientName: card.patient_name,
        appointmentTypeId: card.appointment_type?.id ?? null,
        startsLocal: card.starts_local,
        endsLocal: card.ends_local,
        segments: card.provider_segments.map((segment) => ({
          role: segment.role,
          providerId: segment.provider_id,
        })),
      },
      book.timezone,
    );
  }

  async function previewMove(card: AppointmentPayload, target: MoveTarget): Promise<string | null> {
    const placed = placementOf(card);
    if (placed === null) return 'This visit cannot be rescheduled.';
    try {
      await checkMove(card.appointment_id, moveRequest(placed, target.startsLocal, target.operatoryId));
      return null;
    } catch (error) {
      if (isUnreadableAnswer(error)) return null;
      if (error instanceof ApiError && error.status !== 401) {
        return refusalText(error.body, privacy, error.status);
      }
      if (error instanceof ApiError) onsignedout();
      return null;
    }
  }

  function dragNames(card: AppointmentPayload): Record<string, string> {
    const names: Record<string, string> = {};
    for (const operatory of book?.operatories ?? []) names[operatory.id] = operatory.name;
    for (const segment of card.provider_segments) names[segment.provider_id] = segment.provider_name;
    return names;
  }

  async function dragReschedule(card: AppointmentPayload, target: MoveTarget): Promise<void> {
    if (booking) return;
    const placed = placementOf(card);
    if (placed === null) {
      appointmentToast = {
        text: 'This visit cannot be rescheduled.',
        body: null,
        appointmentId: null,
        eventId: null,
      };
      return;
    }
    booking = true;
    try {
      const body = moveRequest(placed, target.startsLocal, target.operatoryId);
      const moved = await rescheduleAppointment(card.appointment_id, {
        idempotency_key: newIdempotencyKey(),
        ...body,
      });
      appointmentToast = {
        text: rescheduledMessage(
          card.patient_name,
          moved.warnings,
          dragNames(card),
          moved.reliability_warning ?? null,
          privacy,
        ),
        body: null,
        appointmentId: card.appointment_id,
        eventId: moved.event_id,
      };
      pendingSelection = card.appointment_id;
      reload += 1;
    } catch (error) {
      noteFailure(error);
    } finally {
      booking = false;
    }
  }

  function isGapFillLive(token: number): boolean {
    return gapFill !== null && gapFill.token === token;
  }

  function closeGapFill() {
    if (gapFill !== null && gapFill.filling) return;
    gapFillToken += 1;
    gapFill = null;
  }

  function openGapFill(gap: EmptyGap) {
    if (!scheduleReadsAllowed() || officeId === '' || date === '' || span !== 'day' || view !== 'operatory') {
      return;
    }
    const wantedOffice = officeId;
    const wantedDate = date;
    const token = ++gapFillToken;
    gapFill = {
      token,
      officeId: wantedOffice,
      date: wantedDate,
      operatoryId: gap.operatoryId,
      operatoryName: gap.operatoryName,
      from: gap.from,
      to: gap.to,
      startsLocal: gap.startsLocal,
      durationMinutes: gap.durationMinutes,
      loading: true,
      filling: false,
      error: '',
      candidates: [],
    };
    readGapCandidates(wantedOffice, wantedDate, gap.operatoryId, gap.startsLocal, gap.durationMinutes)
      .then((candidates) => {
        if (!isGapFillLive(token) || gapFill === null) return;
        gapFill = { ...gapFill, loading: false, candidates };
      })
      .catch((error: unknown) => {
        if (!isGapFillLive(token) || gapFill === null) return;
        if (error instanceof ApiError && error.status === 401) {
          gapFill = null;
          onsignedout();
          return;
        }
        gapFill = { ...gapFill, loading: false, error: failureText(error) };
      });
  }

  async function fillGapWithCandidate(candidate: GapCandidatePayload): Promise<void> {
    const current = gapFill;
    if (
      current === null ||
      current.filling ||
      booking ||
      !candidate.can_fill ||
      candidate.provider_id === null
    ) {
      return;
    }
    const token = current.token;
    const operatoryName = current.operatoryName;
    const body = {
      idempotency_key: newIdempotencyKey(),
      starts_local: current.startsLocal,
      minutes: candidate.duration_minutes,
      operatory_id: current.operatoryId,
      provider_id: candidate.provider_id,
      exam_dentist_id: candidate.exam_dentist_id,
    };
    gapFill = { ...current, filling: true };
    booking = true;
    try {
      const placed =
        candidate.source === 'asap'
          ? await rescheduleAppointment(candidate.appointment_id, body)
          : await rebookAppointment(candidate.appointment_id, body);
      if (isGapFillLive(token)) {
        gapFillToken += 1;
        gapFill = null;
      }
      const who =
        candidate.patient_name !== null ? displayName(candidate.patient_name, privacy) : null;
      appointmentToast = {
        text: who !== null ? `Filled ${operatoryName} with ${who}.` : `Filled ${operatoryName}.`,
        body: null,
        appointmentId: placed.appointment_id,
        eventId: placed.event_id,
      };
      pendingSelection = placed.appointment_id;
      reload += 1;
    } catch (error) {
      if (isGapFillLive(token) && gapFill !== null) {
        gapFill = { ...gapFill, filling: false };
      }
      noteFailure(error);
    } finally {
      booking = false;
    }
  }

  function stepDay(from: string, direction: 1 | -1): string {
    return shiftDate(from, span === 'week' ? 7 * direction : direction);
  }

  function openDay(day: string, appointmentId?: string) {
    if (appointmentId !== undefined) {
      if (
        date === day &&
        book !== null &&
        book.appointments.some((entry) => entry.appointment_id === appointmentId)
      ) {
        selectedId = appointmentId;
        pendingSelection = null;
      } else {
        pendingSelection = appointmentId;
        if (date === day) reload += 1;
      }
    }
    date = day;
    span = 'day';
  }

  async function askDate(prompt: string): Promise<string> {
    await Promise.resolve();
    return commandMenu.typed(prompt, { kind: 'date', today });
  }

  async function askTime(prompt: string): Promise<string> {
    await Promise.resolve();
    return commandMenu.typed(prompt, { kind: 'time' });
  }

  function bookingFlowBase(patientId: string, patientName: string, from: string, office: string) {
    const chairs: Record<string, string> = {};
    for (const operatory of book?.operatories ?? []) chairs[operatory.id] = operatory.name;
    return {
      patientId,
      patientName,
      officeId: office,
      date: from,
      privacy,
      chairs,
      ask: async (options: readonly SelectOption[], prompt: string, confirms?: boolean, note?: string) => {
        await Promise.resolve();
        const value = await commandMenu.select(options, { prompt, confirms, note });
        if (typeof value !== 'string') throw new MenuCancel();
        return value;
      },
      askText: async (prompt: string, note?: string) => {
        await Promise.resolve();
        return commandMenu.input(prompt, note === undefined ? undefined : { note });
      },
      askDate,
      askTime,
      wait: <T>(read: Promise<T>) => commandMenu.wait(read),
      loadHistory: async () => {
        const current = shellState.current();
        if (current === null || current.patientId !== patientId) return null;
        const chartId = current.chartId;
        if (chartId === null || chartId === '') return null;
        return bookingHistory(chartId, office);
      },
      loadReliability: () => readPatientReliability(patientId, office).catch(() => null),
      loadTypes: () => listAppointmentTypes(office),
      loadProviders: (appointmentTypeId: string) =>
        bookingProviders(office, from, appointmentTypeId, patientId),
      loadOpenings: (search: OpeningSearch) =>
        bookingOpenings(
          office,
          search.appointmentTypeId,
          patientId,
          search.minutes,
          search.from,
          search.through,
          search.provider,
          search.examDentist,
        ),
      book: (body: BookAppointmentRequest) => bookAppointment(body),
      onResubmitPredetermination: onresubmitpredetermination,
      newKey: () => newIdempotencyKey(),
    };
  }

  function finishBookingRun(run: Promise<BookedVisit | null>, afterBooked?: () => void) {
    void run
      .then(
        (visit) => {
          if (visit === null) return;
          appointmentToast = {
            text: visit.message,
            body: null,
            appointmentId: visit.appointmentId,
            eventId: visit.eventId,
          };
          pendingSelection = visit.appointmentId;
          recallRefresh += 1;
          if (date === visit.date) reload += 1;
          else {
            date = visit.date;
            monthRefresh += 1;
          }
          afterBooked?.();
        },
        (error: unknown) => {
          noteFailure(error);
        },
      )
      .finally(() => {
        booking = false;
      });
  }

  function startBooking(patientId: string, patientName: string, from: string, afterBooked?: () => void) {
    if (officeId === '' || booking) return;
    booking = true;
    const office = officeId;
    finishBookingRun(
      runBookAppointment({
        ...bookingFlowBase(patientId, patientName, from, office),
        loadOpenPlanItems: async () => {
          const current = shellState.current();
          if (current === null || current.patientId !== patientId) return [];
          const chartId = current.chartId;
          if (chartId === null || chartId === '') return [];
          const items = await bookablePlanItems(chartId, office);
          return items.map((item) => ({
            id: item.plan_item_id,
            label: bookableItemLabel(item),
            sentLabDueOn: item.sent_lab_due_on,
            expiredPredeterminationOn: item.expired_predetermination_on,
          }));
        },
      }),
      afterBooked,
    );
  }

  function startNextRecall(card: AppointmentPayload) {
    const type = card.appointment_type;
    if (officeId === '' || booking || type === null || today === '') return;
    booking = true;
    const office = officeId;
    finishBookingRun(
      runBookNextRecall({
        ...bookingFlowBase(card.patient_id, card.patient_name, today, office),
        appointmentTypeId: type.id,
      }),
    );
  }

  function startPlanBooking(patientId: string, patientName: string, from: string) {
    if (officeId === '' || booking) return;
    booking = true;
    const office = officeId;
    finishBookingRun(
      runBookFromPlan({
        ...bookingFlowBase(patientId, patientName, from, office),
        loadPlanItems: async () => {
          const current = shellState.current();
          if (current === null || current.patientId !== patientId) return [];
          const chartId = current.chartId;
          if (chartId === null || chartId === '') return [];
          return bookablePlanItems(chartId, office);
        },
      }),
    );
  }

  function notice(text: string): void {
    appointmentToast = { text, body: null, appointmentId: null, eventId: null };
  }

  async function chooseAttention(): Promise<void> {
    const options = attentionOptions(visibleCards);
    if (options.length === 0) {
      notice('Nothing needs attention.');
      return;
    }
    await Promise.resolve();
    try {
      const picked = await commandMenu.select(options, { prompt: 'Needs attention' });
      attention = queues.find((entry) => entry.queue === picked)?.queue ?? attention;
    } catch (error) {
      if (!(error instanceof MenuCancel)) throw error;
    }
  }

  async function chairsAt(visitOffice: string): Promise<Record<string, string>> {
    const operatories =
      book !== null && book.office_id === visitOffice
        ? book.operatories
        : scheduleReadsAllowed()
          ? (await readDayBook(visitOffice, today)).operatories
          : [];
    const chairs: Record<string, string> = {};
    for (const operatory of operatories) chairs[operatory.id] = operatory.name;
    return chairs;
  }

  async function runRebookFor(placed: RebookVisit, visitOffice: string): Promise<void> {
    const from = today;
    const visit = await runRebook({
      visit: placed,
      officeId: visitOffice,
      date: from,
      privacy,
      chairs: await chairsAt(visitOffice),
      ask: async (options, prompt, confirms) => {
        await Promise.resolve();
        const value = await commandMenu.select(options, { prompt, confirms });
        if (typeof value !== 'string') throw new MenuCancel();
        return value;
      },
      askText: async (prompt) => {
        await Promise.resolve();
        return commandMenu.input(prompt);
      },
      askDate,
      askTime,
      wait: (read) => commandMenu.wait(read),
      loadTypes: () => listAppointmentTypes(visitOffice),
      loadProviders: (appointmentTypeId) =>
        bookingProviders(visitOffice, from, appointmentTypeId, placed.patientId),
      loadOpenings: (search) =>
        bookingOpenings(
          visitOffice,
          search.appointmentTypeId,
          placed.patientId,
          search.minutes,
          search.from,
          search.through,
          search.provider,
          search.examDentist,
        ),
      rebook: (body) => rebookAppointment(placed.appointmentId, body),
      newKey: () => newIdempotencyKey(),
    });
    if (visit === null) return;
    appointmentToast = {
      text: visit.message,
      body: null,
      appointmentId: visit.appointmentId,
      eventId: visit.eventId,
    };
    pendingSelection = visit.appointmentId;
    recallRefresh += 1;
    if (visitOffice !== officeId) {
      officeId = visitOffice;
      date = visit.date;
    } else if (date === visit.date) reload += 1;
    else {
      date = visit.date;
      monthRefresh += 1;
    }
  }

  async function rebookRow(row: CancelledVisitPayload): Promise<void> {
    const zone = offices.find((entry) => entry.id === row.office_id)?.timezone ?? office?.timezone ?? null;
    const placed = zone === null ? null : rebookPlacement(row, zone);
    if (placed === null || today === '') {
      notice(NOTHING_TO_DO);
      return;
    }
    await runRebookFor(placed, row.office_id);
  }

  async function chooseCancelled(row: CancelledVisitPayload): Promise<void> {
    if (booking) return;
    const actions = rowActions(row);
    if (actions.length === 0) {
      notice(NOTHING_TO_DO);
      return;
    }
    booking = true;
    try {
      await Promise.resolve();
      const action = await commandMenu.select(actions, {
        prompt: displayName(row.patient_name, privacy),
      });
      if (action === 'rebook') await rebookRow(row);
    } catch (error) {
      if (!(error instanceof MenuCancel)) noteFailure(error);
    } finally {
      booking = false;
    }
  }

  async function chooseUnscheduled(): Promise<void> {
    const options = chooseOptions(cancelledRows, asapRows, privacy);
    if (options.length === 0) {
      notice('No cancelled or ASAP visits.');
      return;
    }
    await Promise.resolve();
    try {
      const picked = await commandMenu.select(options, { prompt: 'Unscheduled and ASAP' });
      const choice = typeof picked === 'string' ? visitChoice(picked) : null;
      if (choice === null) return;
      if (choice.list === 'asap') {
        const row = asapRows.find((entry) => entry.appointment_id === choice.appointmentId);
        if (row !== undefined) showVisit(foundVisits([row])[0]);
        return;
      }
      const row = cancelledRows.find((entry) => entry.appointment_id === choice.appointmentId);
      if (row !== undefined) await chooseCancelled(row);
    } catch (error) {
      if (!(error instanceof MenuCancel)) throw error;
    }
  }

  async function chooseOffice(): Promise<void> {
    await Promise.resolve();
    try {
      const picked = await commandMenu.select(typeOptions(offices), { prompt: 'Office' });
      if (typeof picked === 'string') officeId = picked;
    } catch (error) {
      if (!(error instanceof MenuCancel)) throw error;
    }
  }

  async function chooseDay(from: string): Promise<void> {
    if (from === '') return;
    await Promise.resolve();
    const options = weekDates(from).map((day, index) => ({
      id: day,
      label: longDate(day),
      key: String(index + 1),
      glyph: 'calendar',
    }));
    try {
      const picked = await commandMenu.select(options, { prompt: 'Day' });
      if (typeof picked === 'string') openDay(picked);
    } catch (error) {
      if (!(error instanceof MenuCancel)) throw error;
    }
  }

  async function chooseScheduleDate(fromToday: string, fromDate: string): Promise<void> {
    const baseToday = fromToday !== '' ? fromToday : today || date;
    const anchor = fromDate !== '' ? fromDate : date || baseToday;
    await Promise.resolve();
    try {
      const chosen = await commandMenu.typed('Go to date', { kind: 'schedule_date', today: baseToday, anchor });
      date = chosen;
      datePickerOpen = false;
      recallOpen = false;
    } catch (error) {
      if (!(error instanceof MenuCancel)) throw error;
    }
  }

  function bookCurrent(ctx: MenuContext): void {
    const patient = ctx.current;
    const from = ctx.date;
    if (patient == null || from == null || from === '') return;
    startBooking(patient.patientId, patient.name ?? UNNAMED_PATIENT_LABEL, from);
  }

  function bookPlanCurrent(ctx: MenuContext): void {
    const patient = ctx.current;
    const from = ctx.date;
    if (patient == null || from == null || from === '') return;
    startPlanBooking(patient.patientId, patient.name ?? UNNAMED_PATIENT_LABEL, from);
  }

  async function rescheduleCard(
    card: AppointmentPayload,
    from: string,
    shownBook: DayBookPayload | null,
  ): Promise<boolean> {
    const placed = placementOf(card);
    if (placed === null) {
      appointmentToast = {
        text: 'This visit cannot be rescheduled.',
        body: null,
        appointmentId: null,
        eventId: null,
      };
      return false;
    }
    booking = true;
    const office = officeId;
    const chairs: Record<string, string> = {};
    for (const operatory of shownBook?.operatories ?? []) chairs[operatory.id] = operatory.name;
    try {
      const visit = await runReschedule({
        officeId: office,
        date: from,
        visit: placed,
        labDueOn: sentLabDueOn(card.lab),
        privacy,
        chairs,
        ask: async (options, prompt, confirms) => {
          await Promise.resolve();
          const value = await commandMenu.select(options, { prompt, confirms });
          if (typeof value !== 'string') throw new MenuCancel();
          return value;
        },
        askText: async (prompt) => {
          await Promise.resolve();
          return commandMenu.input(prompt);
        },
        askDate,
        askTime,
        wait: (read) => commandMenu.wait(read),
        loadProviders: (appointmentTypeId) =>
          bookingProviders(office, from, appointmentTypeId, placed.patientId),
        loadOpenings: (search) =>
          bookingOpenings(
            office,
            search.appointmentTypeId,
            placed.patientId,
            search.minutes,
            search.from,
            search.through,
            search.provider,
            search.examDentist,
            search.appointmentId,
          ),
        reschedule: (body) => rescheduleAppointment(placed.appointmentId, body),
        newKey: () => newIdempotencyKey(),
      });
      if (visit === null) return false;
      appointmentToast = {
        text: visit.message,
        body: null,
        appointmentId: visit.appointmentId,
        eventId: visit.eventId,
      };
      pendingSelection = visit.appointmentId;
      if (date === visit.date) reload += 1;
      else {
        date = visit.date;
        monthRefresh += 1;
      }
      return true;
    } catch (error) {
      noteFailure(error);
      return false;
    } finally {
      booking = false;
    }
  }

  async function visitOnDay(
    visitOffice: string,
    appointmentId: string,
    on: string,
  ): Promise<{ card: AppointmentPayload; day: DayBookPayload } | null> {
    try {
      const day = await readDayBook(visitOffice, on);
      const card = day.appointments.find((entry) => entry.appointment_id === appointmentId);
      return card === undefined ? null : { card, day };
    } catch (error) {
      noteFailure(error);
      return null;
    }
  }

  let shiftingDay = false;

  async function startShiftDay(card: AppointmentPayload): Promise<void> {
    if (shiftingDay || office === null || acting || booking) return;
    shiftingDay = true;
    try {
      const outcome = await runShiftDay({
        selected: card,
        cards: book?.appointments ?? [],
        privacy,
        menu: commandMenu,
        wait: (read) => commandMenu.wait(read),
        shift: (minutes, untilLocal) =>
          shiftProviderDay(card.appointment_id, {
            idempotency_key: newIdempotencyKey(),
            minutes,
            until_local: untilLocal,
          }),
      });
      if (outcome !== null) {
        appointmentToast = {
          text: shiftedSummary(outcome),
          body: null,
          appointmentId: null,
          eventId: null,
        };
        reload += 1;
      }
    } catch (error) {
      noteFailure(error);
    } finally {
      shiftingDay = false;
    }
  }

  let closingDay = false;

  async function startCloseDay(): Promise<void> {
    if (closingDay || office === null || acting || booking) return;
    closingDay = true;
    const visitOffice = office;
    try {
      const outcome = await runCloseDay({
        officeName: visitOffice.name,
        officePermissions: [...held],
        privacy,
        askDate,
        menu: commandMenu,
        wait: (read) => commandMenu.wait(read),
        preview: (on) => readClosurePreview(visitOffice.id, on),
        close: async (on, name) => {
          await closeOfficeDay(visitOffice.id, { idempotency_key: newIdempotencyKey(), on, name });
          openDay(on);
          reload += 1;
        },
        move: async (visit, on) => {
          const found = await visitOnDay(visitOffice.id, visit.appointment_id, on);
          return found !== null && (await rescheduleCard(found.card, on, found.day));
        },
        cancel: async (visit, on) => {
          const found = await visitOnDay(visitOffice.id, visit.appointment_id, on);
          return found !== null && (await cancelVisit(found.card, found.day, undefined, undefined));
        },
      });
      if (outcome !== null) {
        appointmentToast = {
          text: closedSummary(visitOffice.name, outcome),
          body: null,
          appointmentId: null,
          eventId: null,
        };
      }
    } catch (error) {
      noteFailure(error);
    } finally {
      closingDay = false;
    }
  }

  function showVisit(visit: FoundVisit): void {
    if (officeId === visit.officeId && date === visit.date) {
      selectedId = visit.appointmentId;
      return;
    }
    pendingSelection = visit.appointmentId;
    officeId = visit.officeId;
    date = visit.date;
  }

  const run = scheduleRun({
    view_operatory: () => {
      view = 'operatory';
    },
    view_provider: () => {
      view = 'provider';
    },
    toggle_week: (ctx) => {
      span = ctx.span === 'week' ? 'day' : 'week';
    },
    goto_today: (ctx) => {
      if (ctx.today) date = ctx.today;
    },
    goto_next: (ctx) => {
      if (ctx.date) date = stepDay(ctx.date, 1);
    },
    goto_previous: (ctx) => {
      if (ctx.date) date = stepDay(ctx.date, -1);
    },
    open_patient_chart: (ctx) => {
      const patient = ctx.current;
      if (patient == null) return;
      if (patient.chartId === null) {
        appointmentToast = {
          text: noChartText(displayName(patient.name ?? UNNAMED_PATIENT_LABEL, ctx.privacy === true)),
          body: null,
          appointmentId: null,
          eventId: null,
        };
        return;
      }
      onopenchart(patient.chartId);
    },
    goto_next_visit: (ctx) => {
      if (recallOpen) {
        recall?.move(1);
        return;
      }
      const next = stepVisit(ctx.visits ?? [], ctx.selection ?? null, 1);
      if (next !== null) selectedId = next;
    },
    goto_previous_visit: (ctx) => {
      if (recallOpen) {
        recall?.move(-1);
        return;
      }
      const next = stepVisit(ctx.visits ?? [], ctx.selection ?? null, -1);
      if (next !== null) selectedId = next;
    },
    show_next_visit: (ctx) => {
      const visit = ctx.current?.nextVisit;
      if (visit == null) return;
      showVisit(visit);
    },
    book_appointment: bookCurrent,
    book_from_plan: bookPlanCurrent,
    book_next_recall: (ctx) => {
      const card = selected;
      if (card == null || card.appointment_id !== ctx.selection) return;
      startNextRecall(card);
    },
    goto_recall: () => {
      recallOpen = true;
    },
    goto_schedule: () => {
      recallOpen = false;
    },
    goto_attention: () => {
      void chooseAttention();
    },
    attention_clear: () => {
      attention = null;
    },
    goto_unscheduled: () => {
      void chooseUnscheduled();
    },
    goto_office: () => {
      void chooseOffice();
    },
    open_day: (ctx) => {
      void chooseDay(ctx.date ?? '');
    },
    goto_date: (ctx) => {
      void chooseScheduleDate(ctx.today ?? '', ctx.date ?? '');
    },
    find_opening_clear: () => {
      openingMinutes = null;
    },
    recall_due: () => {
      recallView = 'due';
    },
    recall_unbooked: () => {
      recallView = 'unbooked';
    },
    recall_book: () => {
      recall?.bookHighlighted();
    },
    recall_outcome: () => {
      void recall?.recordOutcome();
    },
    recall_back: () => {
      recallOpen = false;
    },
    toggle_density: (ctx) => {
      density = ctx.density === 'compact' ? 'comfortable' : 'compact';
    },
    confirm_appointment: (ctx) => {
      void runAppointment('confirm', ctx);
    },
    leave_message: (ctx) => {
      void runAppointment('left_message', ctx);
    },
    mark_arrived: (ctx) => {
      void runAppointment('arrive', ctx);
    },
    seat_patient: (ctx) => {
      void runAppointment('seat', ctx);
    },
    check_out: (ctx) => {
      void runAppointment('check_out', ctx);
    },
    mark_no_show: (ctx) => {
      void runAppointment('no_show', ctx);
    },
    cancel_appointment: (ctx) => {
      void startCancel(ctx);
    },
    reschedule_appointment: (ctx) => {
      const card = selected;
      const from = ctx.date;
      if (card == null || from == null || from === '' || officeId === '' || booking) return;
      if (card.appointment_id !== ctx.selection) return;
      void rescheduleCard(card, from, book);
    },
    convert_to_try_in: (ctx) => {
      const card = selected;
      if (card == null || card.appointment_id !== ctx.selection) return;
      void startTryIn(card);
    },
    record_lab_contact: (ctx) => {
      const card = selected;
      if (card == null || card.appointment_id !== ctx.selection) return;
      void startLabContact(card);
    },
    shift_provider_day: (ctx) => {
      const card = selected;
      if (card == null || card.appointment_id !== ctx.selection) return;
      void startShiftDay(card);
    },
    good_faith_estimate: (ctx) => {
      const card = selected;
      if (card == null || card.appointment_id !== ctx.selection) return;
      ongoodfaith(card);
    },
    scan_insurance_card: (ctx) => {
      const card = selected;
      if (card == null || card.appointment_id !== ctx.selection) return;
      onscancard(card);
    },
    collect_deposit: (ctx) => {
      const card = selected;
      if (card == null || card.appointment_id !== ctx.selection) return;
      void startCollectDeposit(card);
    },
    close_office_day: () => {
      void startCloseDay();
    },
    find_opening_30: () => {
      const minutes = openingLength('3');
      if (minutes !== null) openingMinutes = minutes;
    },
    find_opening_60: () => {
      const minutes = openingLength('6');
      if (minutes !== null) openingMinutes = minutes;
    },
    find_opening_90: () => {
      const minutes = openingLength('9');
      if (minutes !== null) openingMinutes = minutes;
    },
    undo_last: undoLast,
  });

  const menuRun = { ...run, [BREAK_GLASS_RUN]: { fn: () => void runBreakGlass() } };

  async function startCollectDeposit(card: AppointmentPayload): Promise<void> {
    if (acting || card.deposit === null || !card.deposit.allowed_actions.includes('collect')) return;
    acting = true;
    booking = true;
    try {
      const collected = await runCollectDeposit({
        appointmentId: card.appointment_id,
        patientName: displayName(card.patient_name, privacy),
        requiredCents: card.deposit.required_cents,
        menu: commandMenu,
        collect: collectAppointmentDeposit,
        newKey: newIdempotencyKey,
      });
      appointmentToast = {
        text: `Deposit collected (${formatCents(collected.collected_cents)}) · ${collected.confirmation_text ?? collected.policy_notice}`,
        body: null,
        appointmentId: card.appointment_id,
        eventId: null,
        ledgerPatient: null,
      };
      await refreshBook();
    } catch (error) {
      if (error instanceof WaitlistPolicyStopped) {
        appointmentToast = {
          text: error.message,
          body: null,
          appointmentId: null,
          eventId: null,
          ledgerPatient: null,
        };
      } else {
        noteFailure(error);
      }
    } finally {
      acting = false;
      booking = false;
    }
  }

  async function runBreakGlass(): Promise<void> {
    if (acting) return;
    const patientId = currentPatient?.patientId ?? null;
    if (patientId == null || patientId === '') return;
    acting = true;
    try {
      const picked = await commandMenu.select(reasonChoices(breakGlassReasons), {
        prompt: 'Break glass reason',
      });
      if (typeof picked !== 'string') return;
      const note = await commandMenu.input('Note');
      const opened = await openBreakGlass(patientId, {
        idempotency_key: newIdempotencyKey(),
        reason_code: picked,
        reason_text: note === '' ? null : note,
      });
      await reloadPermissions();
      appointmentToast = {
        text: office ? `Break glass open until ${clockAt(office.timezone, opened.expires_at)}` : 'Break glass open',
        body: null,
        appointmentId: null,
        eventId: null,
      };
    } catch (error) {
      if (error instanceof MenuCancel) return;
      noteFailure(error);
    } finally {
      acting = false;
    }
  }

  function blocksHotkey(target: EventTarget | null, key: string): boolean {
    const kind = fieldKind(target);
    if (kind === 'select') {
      return key === 'ArrowUp' || key === 'ArrowDown' || key === 'ArrowLeft' || key === 'ArrowRight';
    }
    if (kind === 'activation') return key === 'Enter';
    return kind === 'text';
  }

  function onKeyDown(event: KeyboardEvent) {
    if (undoRequested(event, commandMenu.isOpen(), fieldKind(event.target) === 'text')) {
      event.preventDefault();
      commandMenu.summon('undo');
      return;
    }
    if (screenKeyClaimed(event, commandMenu.isOpen() || shellState.locked())) return;
    if (gapFill !== null) {
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        closeGapFill();
        return;
      }
      if (event.key !== 'Tab' && event.key !== 'Enter' && event.key !== ' ') {
        event.preventDefault();
        return;
      }
    }
    if (accountOpen) {
      if (event.key === 'Escape') {
        event.preventDefault();
        accountOpen = false;
        return;
      }
      if (event.key === 'q') {
        event.preventDefault();
        accountOpen = false;
        commandMenu.summon('signout');
        return;
      }
      if (event.key !== 'Tab' && event.key !== 'Enter' && event.key !== ' ') {
        event.preventDefault();
        return;
      }
    }
    if (datePickerOpen) {
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        closeDatePicker(true);
      }
      return;
    }
    if (blocksHotkey(event.target, event.key)) return;
    if (event.key === 'Escape' && appointmentToast !== null) {
      event.preventDefault();
      appointmentToast = null;
      return;
    }
    if (event.key === 's' && toastShowId !== null) {
      event.preventDefault();
      showConflictCard();
      return;
    }
    if (event.key === 'l' && toastLedger !== null) {
      event.preventDefault();
      onshowledger(toastLedger);
      return;
    }
    if (event.key === 'Escape' && recallOpen) {
      event.preventDefault();
      recallOpen = false;
      return;
    }
    if (!scheduleWithheld && !recallOpen && span === 'day') {
      if (nameFilter !== '') {
        if (event.key === 'Escape') {
          event.preventDefault();
          nameFilter = '';
          nameMatchIndex = 0;
          return;
        }
        if (event.key === 'Backspace') {
          event.preventDefault();
          nameFilter = nameFilter.slice(0, -1);
          nameMatchIndex = 0;
          return;
        }
        if (event.key === 'Enter') {
          event.preventDefault();
          if (activeMatchId !== null) {
            selectedId = activeMatchId;
            grid?.scrollToCard(activeMatchId);
          }
          nameFilter = '';
          nameMatchIndex = 0;
          return;
        }
        if ((event.key === 'Tab' || event.key === 'ArrowDown' || event.key === 'ArrowUp') && nameMatches.length > 0) {
          event.preventDefault();
          const step = event.key === 'ArrowUp' || (event.key === 'Tab' && event.shiftKey) ? -1 : 1;
          nameMatchIndex = (nameMatchIndex + step + nameMatches.length) % nameMatches.length;
          const nextId = nameMatches[nameMatchIndex];
          if (nextId !== undefined) grid?.scrollToCard(nextId);
          return;
        }
        if (isNameFilterChar(event, true)) {
          event.preventDefault();
          nameFilter += event.key;
          nameMatchIndex = 0;
          return;
        }
      }
      if (jumpColumn !== null) {
        if (event.key === 'Escape') {
          event.preventDefault();
          jumpColumn = null;
          return;
        }
        if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
          event.preventDefault();
          const count = grid?.columnCount() ?? 0;
          if (count > 0) {
            jumpColumn = stepColumnIndex(jumpColumn, count, event.key === 'ArrowRight' ? 1 : -1);
          }
          return;
        }
        if (event.key === 'Enter') {
          event.preventDefault();
          const visible = grid?.visibleCardIdsInColumn(jumpColumn) ?? [];
          if (visible[0] !== undefined) selectedId = visible[0];
          jumpColumn = null;
          return;
        }
        const cardIndex = digitKeyIndex(event);
        if (cardIndex !== null) {
          event.preventDefault();
          const visible = grid?.visibleCardIdsInColumn(jumpColumn) ?? [];
          if (visible[cardIndex] !== undefined) selectedId = visible[cardIndex];
          jumpColumn = null;
          return;
        }
      }
      const colIndex = digitKeyIndex(event);
      if (colIndex !== null) {
        const count = grid?.columnCount() ?? 0;
        if (colIndex < count) {
          event.preventDefault();
          jumpColumn = colIndex;
          return;
        }
      }
      if (isNameFilterChar(event, false)) {
        event.preventDefault();
        jumpColumn = null;
        nameFilter = event.key;
        nameMatchIndex = 0;
        return;
      }
    }
    if (!scheduleWithheld) {
      if (event.key === 'ArrowDown' && !event.shiftKey) {
        event.preventDefault();
        if (recallOpen) recall?.move(1);
        else if (span === 'day') grid?.scrollByHours(1);
        return;
      }
      if (event.key === 'ArrowUp' && !event.shiftKey) {
        event.preventDefault();
        if (recallOpen) recall?.move(-1);
        else if (span === 'day') grid?.scrollByHours(-1);
        return;
      }
      if (event.key === 'ArrowLeft' && date !== '') {
        event.preventDefault();
        date = event.shiftKey ? shiftMonth(date, -1) : shiftDate(date, -1);
        return;
      }
      if (event.key === 'ArrowRight' && date !== '') {
        event.preventDefault();
        date = event.shiftKey ? shiftMonth(date, 1) : shiftDate(date, 1);
        return;
      }
    }
    const route = scheduleHotkeys[event.key];
    if (route === undefined) return;
    event.preventDefault();
    commandMenu.summon(route);
  }

  $effect(() => {
    if (officeId !== '' && date !== '') {
      onplace?.({ officeId, date, selectedId: selectedId ?? pendingSelection });
    }
  });

  $effect(() => {
    if (selectedId === null) return;
    const card = untrack(() => selected);
    if (card !== null) shellState.adopt(patientFromVisit(card));
  });

  $effect(() => {
    const wanted = intent;
    if (wanted === null || officeId === '' || date === '') return;
    untrack(() => {
      if (wanted.type === 'next_visit') showVisit(wanted.visit);
      else if (wanted.type === 'book_plan') bookPlanCurrent({ ...currentCtx(), current: currentPatient });
      else bookCurrent({ ...currentCtx(), current: currentPatient });
    });
    onintentdone();
  });

  $effect(() => {
    onmenu({ run: menuRun, ctx: currentCtx, loading: screenLoading });
    return () => onmenu(null);
  });
</script>

<svelte:window
  onkeydown={onKeyDown}
  onclick={(event) => {
    if (accountOpen) accountOpen = false;
    if (
      datePickerOpen &&
      !(event.target instanceof Element && event.target.closest('[data-testid="date-picker-anchor"]') !== null)
    ) {
      datePickerOpen = false;
    }
    if (jumpColumn !== null) jumpColumn = null;
    if (
      gapFill !== null &&
      !(event.target instanceof Element && event.target.closest('[data-testid="gap-fill-menu"]') !== null)
    ) {
      closeGapFill();
    }
  }}
/>

<div class="page" class:compact={density === 'compact'}>
  <header class="bar" data-testid="daybook-bar" data-permissions-read={permissionsRead}>
    <div class="left">
      <span class="brand">Prakari</span>
      <label class="sr-only" for="office-select">Office</label>
      <select
        id="office-select"
        class="select"
        value={officeId}
        onchange={(event) => (officeId = event.currentTarget.value)}
      >
        {#each offices as entry (entry.id)}
          <option value={entry.id}>{entry.name}</option>
        {/each}
      </select>
    </div>

    <div class="center">
      {#if !scheduleWithheld}
        <div class="nav">
          <button type="button" class="btn icon" aria-label={spanLabel(scheduleRegistry['goto.previous'].label, span)} onclick={() => (date = stepDay(date, -1))}>
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M15 6l-6 6 6 6"></path></svg>
          </button>
          <button type="button" class="btn" disabled={!today || isToday} onclick={() => (date = today)}>Today</button>
          <button type="button" class="btn icon" aria-label={spanLabel(scheduleRegistry['goto.next'].label, span)} onclick={() => (date = stepDay(date, 1))}>
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 6l6 6-6 6"></path></svg>
          </button>
        </div>
        <div class="date-picker-anchor" data-testid="date-picker-anchor">
          <button
            type="button"
            class="date"
            class:open={datePickerOpen}
            bind:this={dateLabelButton}
            data-testid="date-label"
            data-date={date}
            aria-haspopup="dialog"
            aria-expanded={datePickerOpen}
            title="Choose schedule date"
            onclick={(event) => {
              event.stopPropagation();
              toggleDatePicker();
            }}
          ><span class="date-long">{date ? longDate(date) : ''}</span><span class="date-short">{date ? shortDayDate(date) : ''}</span></button>
          {#if datePickerOpen && date}
            <DateJumpPopover
              {date}
              {today}
              {closedDates}
              onselect={selectScheduleDate}
              onclose={closeDatePicker}
            />
          {/if}
        </div>

        <div class="seg" role="group" aria-label="Range">
          <button type="button" class="btn" class:on={span === 'day'} aria-pressed={span === 'day'} onclick={() => (span = 'day')}>Day</button>
          <button type="button" class="btn" class:on={span === 'week'} aria-pressed={span === 'week'} onclick={() => (span = 'week')}>Week</button>
        </div>

        <div class="seg" role="group" aria-label="Columns">
          <button type="button" class="btn" class:on={view === 'operatory'} aria-pressed={view === 'operatory'} title="Drag a visit to move its chair and time" onclick={() => (view = 'operatory')}>Operatory</button>
          <button type="button" class="btn" class:on={view === 'provider'} aria-pressed={view === 'provider'} title="Provider view is read only" onclick={() => (view = 'provider')}>Provider{#if view === 'provider'}<span class="ro">· read only</span>{/if}</button>
        </div>
      {/if}
      <div class="center-actions">
        {#if commandMenu.offered('find')}
          <button type="button" class="btn find" data-testid="find-patient-button" onclick={() => commandMenu.summon('find')}>Find patient <kbd aria-hidden="true">{FIND_PATIENT_CAP}</kbd></button>
        {/if}
        {#if commandMenu.offered('opening')}
          <button type="button" class="btn primary" data-testid="find-opening-button" onclick={() => commandMenu.summon('opening')}>Find opening <kbd aria-hidden="true">{FIND_OPENING_CAP}</kbd></button>
        {/if}

        {#if commandMenu.offered('view.density')}
          <button
            type="button"
            class="btn icon"
            class:on={density === 'compact'}
            aria-pressed={density === 'compact'}
            aria-label={density === 'compact' ? 'Switch to comfortable density' : 'Switch to compact density'}
            title={density === 'compact' ? 'Compact rows (click for comfortable)' : 'Comfortable rows (click for compact)'}
            onclick={() => (density = density === 'compact' ? 'comfortable' : 'compact')}
          >
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h16"></path></svg>
          </button>
        {/if}

        {#if commandMenu.offered('view.privacy')}
          <button
            type="button"
            class="btn icon"
            class:on={privacy}
            aria-pressed={privacy}
            aria-label="Privacy view"
            title="Privacy view: initials only"
            onclick={() => shellState.togglePrivacy()}
          >
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 3l18 18"></path><path d="M10.6 5.1A10.4 10.4 0 0 1 12 5c5.5 0 9 5.5 9 7a8.6 8.6 0 0 1-2.2 3.2M6.5 6.6C4.2 8 3 10.4 3 12c0 1.5 3.5 7 9 7 1.7 0 3.2-.5 4.5-1.2"></path></svg>
          </button>
        {/if}
      </div>
    </div>

    <div class="right">
      {#if onshowgoals && (held.includes('report.production') || heldAnywhere.includes('report.production'))}
        <button
          type="button"
          class="btn"
          data-testid="nav-practice-goals"
          onclick={onshowgoals}
        >
          Practice analytics
        </button>
      {/if}
      <button
        type="button"
        class="btn"
        aria-haspopup="dialog"
        aria-expanded={menuOpen}
        aria-controls="command-menu"
        aria-keyshortcuts="Meta+K Control+K"
        onclick={() => commandMenu.toggle()}
      >
        Menu <kbd aria-hidden="true">{menuCap}</kbd>
      </button>
      <div class="account">
        <button
          type="button"
          class="avatar"
          data-testid="account-button"
          aria-label="Account"
          aria-haspopup="menu"
          aria-expanded={accountOpen}
          title={userName === '' ? 'Account' : userName}
          onclick={(event) => {
            event.stopPropagation();
            datePickerOpen = false;
            accountOpen = !accountOpen;
          }}
        >
          {#if accountInitials}
            {accountInitials}
          {:else}
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><circle cx="12" cy="8" r="3"></circle><path d="M5 19c1.5-3 4-4.5 7-4.5S17.5 16 19 19"></path></svg>
          {/if}
        </button>
        {#if accountOpen}
          <div class="account-menu" role="menu" data-testid="account-menu">
            <button type="button" class="account-item" role="menuitem" data-testid="account-sign-out" onclick={() => commandMenu.summon('signout')}>
              Sign out <kbd aria-hidden="true">q</kbd>
            </button>
          </div>
        {/if}
      </div>
    </div>
  </header>

  <div class="shell">
    {#if book}
      <div class="rail-slot"><Rail
          {book}
          {date}
          {closedDates}
          {monthOpenings}
          ondate={(next) => (date = next)}
          today={isToday}
          {queues}
          activeQueue={attention}
          cancelled={cancelledRows}
          asap={asapRows}
          {privacy}
          canRebook={held.includes('schedule.book')}
          {reviewCounts}
          {exceptionBadge}
          permissions={[...held, ...heldAnywhere]}
          onreviews={onshowreviews}
          onexceptions={onshowexceptions}
          onrecall={() => (recallOpen = true)}
          onqueue={(queue) => (attention = queue)}
          onchoosecancelled={(row) => void chooseCancelled(row)}
          onchooseasap={(row) => showVisit(foundVisits([row])[0])}
        /></div>
    {:else}
      <div class="rail-slot"></div>
    {/if}

    <main class="center-col">
      {#if scheduleWithheld}
        <p class="withheld" data-testid="schedule-view-notice">{SCHEDULE_WITHHELD}</p>
        {#if noScreenNote !== null}
          <p class="withheld" data-testid="no-screen-note">{noScreenNote}</p>
        {/if}
        {#if offeredGroups.length > 0}
          <section class="panel-card home-list" data-testid="home-offered-list" aria-labelledby="home-offered-heading">
            <h2 class="home-heading" id="home-offered-heading" data-testid="home-offered-heading">{HOME_HEADING}</h2>
            {#each offeredGroups as group (`${group.group}:${group.items.map((item) => item.id).join(' ')}`)}
              <div class="home-group">
                {#if group.group !== ''}
                  <h3 class="panel-title home-group-title">{group.group}</h3>
                {/if}
                {#each group.items as item (item.id)}
                  <button
                    type="button"
                    class="home-row"
                    data-testid="home-offered-row"
                    data-route={item.id}
                    data-path={item.path.join(' ')}
                    onclick={() => commandMenu.summon(item.id)}
                  >
                    <span class="home-path">
                      {#each item.path as key, index (`${item.id}:${index}`)}
                        <kbd>{key}</kbd>
                      {/each}
                    </span>
                    <span class="home-label">{item.label}</span>
                  </button>
                {/each}
              </div>
            {/each}
          </section>
        {/if}
      {:else}
      {#if noticeMessage}
        <div class="notice" role="alert">
          {noticeMessage}
          <button type="button" class="btn" onclick={() => reload++}>Retry</button>
        </div>
      {/if}
      {#if openingMinutes !== null}
        <div class="filter" data-testid="opening-filter" data-minutes={openingMinutes}>
          <span>{openingMinutes} min</span>
          <button
            type="button"
            data-testid="opening-filter-remove"
            aria-label="Remove opening filter"
            onclick={() => (openingMinutes = null)}
          >Remove</button>
        </div>
      {/if}
      {#if attention !== null}
        <div class="filter" data-testid="attention-filter" data-queue={attention}>
          <span>{attentionLabel(attention)}</span>
          <button
            type="button"
            data-testid="attention-filter-remove"
            aria-label="Remove attention filter"
            onclick={() => (attention = null)}
          >Remove</button>
        </div>
      {/if}
      {#if recallOpen && scheduleReadsAllowed()}
        <Recall
          bind:this={recall}
          view={recallView}
          refresh={recallRefresh}
          {privacy}
          canBook={held.includes('schedule.book')}
          onview={(next) => (recallView = next)}
          onclose={() => (recallOpen = false)}
          canRecordContact={canRecordContact}
          onbook={(row, booked) => startBooking(row.patient_id, row.patient_name, today, booked)}
          onhighlight={(bookable) => (recallBookable = bookable)}
          onnotice={notice}
          {onsignedout}
        />
      {:else}
        <div class="gridwrap" aria-busy={loading}>
          {#if span === 'week'}
            <WeekView days={week} {today} {privacy} loading={weekLoading} onopen={openDay} />
          {:else if book}
            <Grid
              bind:this={grid}
              {book}
              {privacy}
              currentPatientId={currentPatient?.patientId ?? null}
              {density}
              {view}
              selectedId={selectedId}
              {nowMinutes}
              now={clock}
              openings={openingGaps}
              onselect={(id) => {
                selectedId = id;
                nameFilter = '';
                nameMatchIndex = 0;
                jumpColumn = null;
              }}
              {previewMove}
              onmove={(card, target) => void dragReschedule(card, target)}
              onemptygap={openGapFill}
              canMove={held.includes('schedule.book')}
              {dimmed}
              {jumpColumn}
              {matchedIds}
              {activeMatchId}
            />
          {/if}
          {#if nameFilter !== ''}
            <div class="jump-bar" data-testid="schedule-name-filter" role="status">
              <span class="jump-label">Find on day:</span>
              <strong class="jump-query">{nameFilter}</strong>
              <span class="jump-count">
                {nameMatches.length === 0
                  ? 'No matches'
                  : nameMatches.length === 1
                    ? '1 match · Enter to select'
                    : `${nameMatches.length} matches · Tab to cycle · Enter to select`}
              </span>
              <span class="jump-esc"><kbd>Esc</kbd></span>
            </div>
          {:else if jumpColumn !== null}
            <div class="jump-bar" data-testid="schedule-column-jump" role="status">
              <span class="jump-label">Column {jumpColumn + 1}</span>
              <span class="jump-count">Press <kbd>1</kbd>–<kbd>9</kbd> to select · <kbd>←</kbd><kbd>→</kbd> switch column</span>
              <span class="jump-esc"><kbd>Esc</kbd></span>
            </div>
          {/if}
          {#if gapFill !== null}
            <div
              class="gap-fill-menu"
              role="dialog"
              aria-labelledby="gap-fill-title"
              aria-busy={gapFill.loading || gapFill.filling}
              data-testid="gap-fill-menu"
              data-operatory-id={gapFill.operatoryId}
              data-start-local={gapFill.startsLocal}
              data-duration={gapFill.durationMinutes}
            >
              <div class="gap-fill-head">
                <div class="gap-fill-titles">
                  <h2 class="gap-fill-title" id="gap-fill-title">Fill {gapFill.operatoryName}</h2>
                  <p class="gap-fill-meta"><span class="mono">{longRange(gapFill.from, gapFill.to)}</span> · <span class="tnum">{gapFill.durationMinutes} min</span></p>
                </div>
                <button
                  type="button"
                  class="btn icon"
                  data-testid="gap-fill-close"
                  aria-label="Close fill menu"
                  disabled={gapFill.filling}
                  onclick={closeGapFill}
                >×</button>
              </div>
              {#if gapFill.loading}
                <p class="gap-fill-status" data-testid="gap-fill-loading">Finding matching visits…</p>
              {:else if gapFill.error !== ''}
                <p class="gap-fill-status" role="alert" data-testid="gap-fill-error">{gapFill.error}</p>
              {:else if gapFill.candidates.length === 0}
                <p class="gap-fill-status" data-testid="gap-fill-empty">No matching ASAP or unscheduled visits fit this gap.</p>
              {:else}
                <div class="gap-fill-list">
                  {#each gapFill.candidates as candidate (candidate.appointment_id)}
                    <button
                      type="button"
                      class="gap-fill-item"
                      data-testid="gap-fill-candidate"
                      data-appointment-id={candidate.appointment_id}
                      data-source={candidate.source}
                      data-matches-zone={candidate.matches_zone}
                      disabled={!candidate.can_fill || gapFill.filling}
                      title={candidate.can_fill ? undefined : held.includes('schedule.book') ? undefined : needsPermission('schedule.book')}
                      onclick={() => void fillGapWithCandidate(candidate)}
                    >
                      <span class="gap-fill-row-top">
                        <span class="gap-fill-name">
                          {candidate.patient_name !== null ? displayName(candidate.patient_name, privacy) : UNNAMED_PATIENT_LABEL}
                        </span>
                        <span class="gap-fill-badges">
                          {#if candidate.matches_zone}
                            <span class="gap-fill-badge zone" data-testid="gap-fill-zone-badge">Matching zone</span>
                          {/if}
                          <span class="gap-fill-badge">{candidate.source === 'asap' ? 'ASAP' : 'Unscheduled'}</span>
                        </span>
                      </span>
                      <span class="gap-fill-row-sub">
                        <span>{candidate.appointment_type_name}</span>
                        <span class="tnum">{candidate.duration_minutes} min</span>
                      </span>
                    </button>
                  {/each}
                </div>
              {/if}
            </div>
          {/if}
        </div>
      {/if}
      {/if}
    </main>

    <div class="panel-slot">
      {#if showCardUndo}
        <button type="button" class="btn undo" data-testid="appointment-undo" onclick={undoSelected}>Undo</button>
      {/if}
      {#if book}
        <SidePanel {book} card={selected} {privacy} {onopenchart} onaction={(route) => commandMenu.summon(route)} />
      {/if}
    </div>
  </div>
  {#if appointmentToast}
    <p class="toast" data-testid="appointment-toast" role="status">
      {toastText}
      {#if toastShowId !== null}
        <button type="button" data-testid="appointment-toast-show" aria-keyshortcuts="s" onclick={showConflictCard}><kbd>s</kbd> Show</button>
      {/if}
      {#if toastLedger !== null}
        <button type="button" data-testid="appointment-toast-ledger" aria-keyshortcuts="l" onclick={() => toastLedger && onshowledger(toastLedger)}><kbd>l</kbd> Ledger</button>
      {/if}
      {#if appointmentToast.eventId !== null}
        <button type="button" data-testid="appointment-toast-undo" aria-keyshortcuts={undoShortcut} onclick={undoToast}><kbd>{undoKey}</kbd> Undo</button>
      {/if}
    </p>
  {/if}
</div>

<style>
  .page {
    min-height: 100vh;
    display: flex;
    flex-direction: column;
  }

  .bar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px 16px;
    min-height: 56px;
    padding: 8px 16px;
    background: var(--surface);
    border-bottom: 1px solid var(--hairline);
  }

  .left,
  .right {
    display: flex;
    align-items: center;
    gap: 12px;
    flex: 0 0 auto;
  }

  .account {
    position: relative;
  }

  .avatar {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    padding: 0;
    border: 1px solid var(--hairline);
    border-radius: 50%;
    background: var(--accent-soft);
    color: var(--accent-ink);
    font-size: 11px;
    font-weight: 700;
  }

  .account-menu {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    z-index: 30;
    min-width: 160px;
    padding: 4px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .account-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
    height: 36px;
    padding: 0 10px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink);
    font-size: 13px;
    font-weight: 500;
    text-align: left;
  }

  .account-item:hover,
  .account-item:focus-visible {
    background: var(--hover);
  }

  .center {
    display: flex;
    align-items: center;
    justify-content: flex-start;
    flex-wrap: wrap;
    gap: 8px 12px;
    flex: 1 1 auto;
  }

  .nav {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .brand {
    font-weight: 700;
    font-size: 17px;
    letter-spacing: -0.02em;
  }

  .date-picker-anchor {
    position: relative;
    display: inline-flex;
    align-items: center;
  }

  .date {
    display: inline-flex;
    align-items: center;
    height: 32px;
    padding: 0 8px;
    border: 1px solid transparent;
    border-radius: var(--radius-card);
    background: transparent;
    color: var(--ink);
    font: inherit;
    font-weight: 600;
    font-size: 14px;
    letter-spacing: -0.01em;
    white-space: nowrap;
    cursor: pointer;
  }

  .date:hover,
  .date:focus-visible {
    background: var(--hover);
    border-color: var(--hairline);
  }

  .date.open {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent-ink);
  }

  .date-short {
    display: none;
  }

  @media (max-width: 1439px) {
    .bar,
    .center {
      column-gap: 8px;
    }

    .date-long {
      display: none;
    }

    .date-short {
      display: inline;
    }
  }

  .select,
  .btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0 10px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font-size: 13px;
    font-weight: 500;
  }

  .btn:hover:not(:disabled) {
    background: #eef0f4;
  }

  .btn:disabled {
    color: var(--muted);
    cursor: default;
  }

  .btn.icon {
    justify-content: center;
    width: 32px;
    padding: 0;
  }

  .seg {
    display: inline-flex;
  }

  .seg .btn {
    border-radius: 0;
  }

  .seg .btn:first-child {
    border-radius: 8px 0 0 8px;
  }

  .seg .btn:last-child {
    border-radius: 0 8px 8px 0;
    border-left: 0;
  }

  .btn kbd,
  .account-item kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    border: 1px solid var(--hairline);
    border-bottom-width: 2px;
    border-radius: 4px;
    background: var(--kbd-bg);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 500;
  }

  .btn.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--on-accent);
  }

  .btn.primary:hover:not(:disabled) {
    background: var(--accent-ink);
  }

  .ro {
    margin-left: 4px;
    font-size: 12px;
    font-weight: 400;
  }

  .center-actions {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
  }

  @media (max-width: 1199px) {
    .bar {
      padding: 8px 12px;
      gap: 8px 12px;
    }

    .left {
      order: 1;
      flex: 1 1 auto;
      min-width: 0;
      gap: 8px;
    }

    .left .select {
      min-width: 0;
      max-width: 100%;
    }

    .right {
      order: 2;
      margin-left: auto;
      gap: 8px;
    }

    .center {
      order: 3;
      flex: 1 0 100%;
      gap: 8px;
      padding-top: 8px;
      border-top: 1px solid var(--hairline);
    }
  }

  @media (max-width: 959px) {
    .center-actions {
      margin-left: 0;
      flex-wrap: wrap;
    }
  }

  @media (any-pointer: coarse), (max-width: 899px) {
    .bar .btn kbd {
      display: none;
    }
  }

  .btn.on {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent-ink);
  }

  .shell {
    flex: 1;
    display: grid;
    grid-template-columns: 264px minmax(0, 1fr) 320px;
    gap: 16px;
    padding: 16px;
    align-items: start;
  }

  .center-col {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
    height: calc(100vh - 124px);
    min-height: 720px;
  }

  .filter {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    align-self: flex-start;
    height: 28px;
    padding: 0 8px 0 10px;
    border: 1px solid var(--accent-line);
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent-ink);
    font-size: 12px;
    font-weight: 600;
  }

  .filter button {
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--accent-ink);
    font-size: 12px;
    font-weight: 600;
    text-decoration: underline;
  }

  .gridwrap {
    position: relative;
    flex: 1;
    min-height: 0;
  }

  .panel-slot {
    height: calc(100vh - 124px);
    min-height: 720px;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .panel-slot :global(.panel) {
    flex: 1;
  }

  .undo {
    align-self: flex-start;
    margin-bottom: 8px;
  }

  .toast {
    position: fixed;
    left: 50%;
    bottom: calc(var(--command-bar-offset) + var(--space-2));
    z-index: 50;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 12px;
    max-width: min(560px, calc(100vw - 32px));
    margin: 0;
    padding: 10px 14px;
    border-radius: 8px;
    background: var(--ink);
    color: #ffffff;
    font-size: 13px;
  }

  .toast kbd {
    font: inherit;
    font-weight: 700;
    opacity: 0.8;
  }

  .toast button {
    padding: 0;
    border: 0;
    background: transparent;
    color: #ffffff;
    font-weight: 700;
    text-decoration: underline;
  }

  .notice {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 12px;
    border: 1px solid #f7ccd2;
    border-radius: 8px;
    background: #fde8ea;
    color: #8a1c2b;
  }

  .withheld {
    margin: 0;
    color: var(--ink);
  }

  .home-list {
    overflow-y: auto;
  }

  .home-group + .home-group {
    margin-top: var(--space-3);
  }

  .home-group-title {
    margin-bottom: var(--space-1);
  }

  .home-row {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    width: 100%;
    padding: var(--space-2);
    border: 0;
    border-bottom: 1px solid var(--hairline);
    background: transparent;
    color: var(--ink);
    font: inherit;
    text-align: left;
  }

  .home-row:hover {
    background: var(--hover);
  }

  .home-path {
    display: inline-flex;
    gap: var(--space-1);
    min-width: 56px;
  }

  .home-row kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 22px;
    padding: 1px 5px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--ground);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }

  .home-label {
    font-weight: 600;
  }

  .home-heading {
    margin: 0 0 var(--space-2);
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--ink);
  }

  .gap-fill-menu {
    position: absolute;
    top: 64px;
    right: 16px;
    z-index: 35;
    width: min(360px, calc(100% - 32px));
    max-height: calc(100% - 80px);
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
    overflow-y: auto;
  }

  .gap-fill-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
  }

  .gap-fill-titles {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .gap-fill-title {
    margin: 0;
    font-size: var(--text-lg);
    font-weight: 600;
    color: var(--ink);
  }

  .gap-fill-meta {
    margin: 0;
    font-size: var(--text-sm);
    color: var(--secondary);
  }

  .gap-fill-status {
    margin: 0;
    font-size: var(--text-base);
    color: var(--secondary);
  }

  .gap-fill-list {
    display: flex;
    flex-direction: column;
  }

  .gap-fill-item {
    display: flex;
    flex-direction: column;
    gap: 4px;
    width: 100%;
    padding: 8px 6px;
    border: 0;
    border-bottom: 1px solid var(--hairline);
    border-radius: 6px;
    background: transparent;
    color: var(--ink);
    text-align: left;
  }

  .gap-fill-item:last-child {
    border-bottom: 0;
  }

  .gap-fill-item:hover:not(:disabled),
  .gap-fill-item:focus-visible:not(:disabled) {
    background: var(--hover);
  }

  .gap-fill-item:disabled {
    color: var(--muted);
  }

  .gap-fill-row-top,
  .gap-fill-row-sub {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .gap-fill-name {
    font-size: var(--text-base);
    font-weight: 600;
  }

  .gap-fill-row-sub {
    font-size: var(--text-sm);
    color: var(--secondary);
  }

  .gap-fill-badges {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
  }

  .gap-fill-badge {
    padding: 2px 6px;
    border: 1px solid var(--chip-border);
    border-radius: var(--chip-radius);
    background: var(--chip-bg);
    color: var(--secondary);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .gap-fill-badge.zone {
    border-color: var(--accent-line);
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  @media (min-width: 901px) {
    .page {
      height: calc(100vh - var(--command-bar-offset));
      min-height: 0;
    }

    .shell {
      min-height: 0;
      grid-template-rows: minmax(0, 1fr);
    }

    .rail-slot {
      height: 100%;
      min-height: 0;
      overflow: auto;
    }

    .center-col,
    .panel-slot {
      height: 100%;
      min-height: 0;
    }
  }

  @media (max-width: 900px) {
    .shell {
      grid-template-columns: minmax(0, 1fr);
    }

    .center-col {
      order: -1;
      height: auto;
      min-height: 0;
    }

    .gridwrap {
      flex: none;
      height: 72vh;
      min-height: 520px;
    }

    .panel-slot {
      height: auto;
      min-height: 0;
    }
  }

  .jump-bar {
    position: absolute;
    left: 50%;
    top: var(--space-2);
    transform: translateX(-50%);
    z-index: 30;
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    padding: var(--space-1) var(--space-3);
    border: 1px solid var(--accent);
    border-radius: 999px;
    background: var(--surface);
    color: var(--ink);
    box-shadow: var(--shadow);
    font-size: var(--text-xs);
    white-space: nowrap;
    pointer-events: none;
  }

  .jump-label {
    font-weight: 600;
    color: var(--secondary);
  }

  .jump-query {
    font-family: var(--font-mono);
    color: var(--ink);
  }

  .jump-count {
    color: var(--muted);
  }

  .jump-bar kbd {
    padding: 0 4px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--ground);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--ink);
  }
</style>
