import type {
  RulePackJson,
  WorkflowPreviewPayload,
  WorkflowRuleSpec,
} from '../menu/workflows';
import type {
  AccumulatorCorrectionPayload,
  ActiveSessionPayload,
  AnalyticsGoalsPayload,
  AddCoverageRequest,
  AssignStaffTaskRequest,
  CancelStaffTaskRequest,
  CompleteStaffTaskRequest,
  CreateSavedWorklistRequest,
  CreateStaffTaskRequest,
  DailyExceptionsFeedPayload,
  ExceptionKindPayload,
  ExceptionSeverityPayload,
  ExceptionThresholdPayload,
  ExecuteWorklistBatchRequest,
  PreviewWorklistBatchRequest,
  RetireSavedWorklistRequest,
  SavedWorklistPayload,
  SetExceptionThresholdsRequest,
  SetWorklistBatchPolicyRequest,
  UpdateSavedWorklistRequest,
  WorklistBatchPolicyPayload,
  WorklistBatchPreviewPayload,
  WorklistBatchResultPayload,
  GlobalAutomationStatusPayload,
  RulePackImportPreviewPayload,
  RulePackImportResultPayload,
  WorkflowAlertPayload,
  WorkflowApprovalPayload,
  WorkflowRulePayload,
  WorkflowRuleVersionPayload,
  WorkflowRulesOverviewPayload,
  WorkflowRunPayload,
  ReopenStaffTaskRequest,
  SnoozeStaffTaskRequest,
  StaffTaskDetailPayload,
  StaffTaskPayload,
  TaskStatePayload,
  DecideSrpRecommendationRequest,
  SrpDecisionOutcomePayload,
  ScanInsuranceCardRequest,
  ScannedCoverageCardPayload,
  CorrectAccumulatorRequest,
  CloseOfficeDayRequest,
  ClosureVisitPayload,
  CommunicationPreferencePayload,
  MarketingConsentPayload,
  OfficeClosedPayload,
  OfficeBillingConfigPayload,
  PlanOfficeFeeSchedulePayload,
  SetOfficeBillingConfigRequest,
  SetPlanOfficeFeeScheduleRequest,
  BookAppointmentRequest,
  BookedAppointmentPayload,
  CancelAppointmentPayload,
  CancelledVisitPayload,
  CancelReasonPayload,
  ApiClientActionRequest,
  ApiClientPayload,
  ApiClientRevokedPayload,
  CreateApiClientRequest,
  CreatedApiClientPayload,
  TlsStatusPayload,
  IntegrationActionRequest,
  IntegrationPayload,
  IntegrationRerunPayload,
  IntegrationStatePayload,
  OutboundMessagingStatusPayload,
  SetOutboundMessagingPauseRequest,
  AcceptedWaitlistOfferPayload,
  AddWaitlistEntryRequest,
  AppointmentDepositPayload,
  ApplyDepositRequest,
  CollectDepositRequest,
  DeclinedWaitlistOfferPayload,
  DepositAppliedPayload,
  LateCancelFeePayload,
  MorningHuddlePayload,
  PracticeExportPayload,
  PracticeExportRequest,
  MenuOverlayPayload,
  PerioThresholdsPayload,
  PracticeScorecardPayload,
  SetAnalyticsGoalsRequest,
  SetMenuOverlayRequest,
  SetPerioThresholdsRequest,
  PracticePoliciesPayload,
  SetPracticePoliciesRequest,
  WaitlistActionRequest,
  WaitlistBoardPayload,
  WaitlistEntryAddedPayload,
  WaitlistEntryRemovedPayload,
  WaiveLateCancelFeeRequest,
  AcceptWebIntakeRequestBody,
  AcceptedWebIntakeRequestPayload,
  DeclineWebIntakeRequestBody,
  OnlineBookingOpeningsPayload,
  OnlineBookingRulePayload,
  OnlineBookingSlotPayload,
  SetOnlineBookingRuleRequest,
  WebIntakeRequestPayload,
  RebookAppointmentRequest,
  ShortNoticePayload,
  RescheduleAppointmentRequest,
  ShiftProviderDayRequest,
  ShiftedDayPayload,
  GiveGoodFaithEstimateRequest,
  GoodFaithCopyPayload,
  GoodFaithReadPayload,
  BookingAppointmentTypePayload,
  BookingHistoryPayload,
  BookingOpeningsPayload,
  BookingProvidersPayload,
  BookablePlanItemPayload,
  GapCandidatePayload,
  MonthOpeningsPayload,
  ChargesPostedPayload,
  AttachClaimDocumentsRequest,
  ClaimActionRequest,
  SubmitClaimRequest,
  RejectClaimRequest,
  DenyClaimRequest,
  AttachableDocumentPayload,
  ClaimCreatedPayload,
  ClaimEventPayload,
  CreateClaimRequest,
  BalanceBillingBlockedPayload,
  EobDisplacesPayload,
  EobPostedPayload,
  ImportRemittanceRequest,
  ImportedRemittancesPayload,
  PatientClaimsPayload,
  PostEobRequest,
  RecoupmentPostedPayload,
  RecoupmentRequest,
  UnpostPaymentRequest,
  UnpostedPaymentPayload,
  ChartCommandRequest,
  ChartCommandResult,
  ChartHeaderPayload,
  ChartNotePayload,
  ChartSummaryPayload,
  CheckPrescriptionRequest,
  MedicalHistoryPayload,
  PrescriptionAnnotationPayload,
  PrescriptionPayload,
  PrescriptionSafetyPayload,
  WritePrescriptionRequest,
  AnnotatePrescriptionRequest,
  ChartVisitPayload,
  ChartEntryPayload,
  ChartEstimatePayload,
  ChartStatePayload,
  ChartStopPayload,
  CoreCommandPayload,
  CoverageAddedPayload,
  CoverageOrderSuggestionPayload,
  CreateDhmoPlanRequest,
  CreatePersonRequest,
  FileSignedFormRequest,
  FiledFormPayload,
  PatientFormsPayload,
  PatientReliabilityPayload,
  ReliabilityPolicyPayload,
  SetReliabilityPolicyRequest,
  RecordHipaaRefusalRequest,
  RecordedHipaaRefusalPayload,
  SubscriberRelationshipPayload,
  CreatedPersonPayload,
  DayBookPayload,
  DocumentPayload,
  DuplicateCandidatePayload,
  DueRecallPayload,
  ErrorPayload,
  FeeScheduleSummaryPayload,
  FeeSetPayload,
  ProviderPlanNetworksPayload,
  ProviderPlanNetworkStatusPayload,
  SetProviderPlanNetworkRequest,
  FlowEventPayload,
  IdleLockPayload,
  InsurancePlanPayload,
  ClosePeriodRequest,
  CloseBlockedPayload,
  ReopenPeriodRequest,
  DaySheetPayload,
  DepositRequest,
  DepositedPayload,
  LabCaseContactRecordedPayload,
  LabCaseTryInPayload,
  LabPayload,
  LabSetPayload,
  ConvertLabCaseTryInRequest,
  RecordLabCaseContactRequest,
  SetLabRequest,
  PeriodClosedPayload,
  FamilyStatementPayload,
  LedgerPayload,
  EnrolMembershipRequest,
  EnrolledMembershipPayload,
  PatientMembershipPayload,
  ReplacementStillBookedPayload,
  ReservationConflictPayload,
  ReservationRolePayload,
  SlotConflictPayload,
  ModePayload,
  MoveCheckPayload,
  OfficePayload,
  OpenPlannedItemPayload,
  OpeningPayload,
  PatientMergePreviewPayload,
  PatientMergeResultPayload,
  PatientPayload,
  PeopleMatchPayload,
  PreviewPatientMergeRequest,
  MergePatientsRequest,
  PerioComparisonPayload,
  PerioExamExportPayload,
  PerioExamPayload,
  PerioExamSummaryPayload,
  PerioExamVersionsPayload,
  PerioSiteConflictPayload,
  PerioSitePayload,
  RecordPerioSurfaceRecessionRequest,
  RecordPerioSurfaceRecessionResponse,
  StagingEvidencePayload,
  PersonHitPayload,
  BreakglassReviewPayload,
  BreakglassReviewedPayload,
  BreakglassWindowPayload,
  OpenBreakglassRequest,
  ReviewBreakglassRequest,
  UndoBreakglassReviewRequest,
  PermissionsPayload,
  EndPaymentPlanRequest,
  EndSessionRequest,
  EnrollSecondFactorRequest,
  PaymentPlanIdPayload,
  PaymentTakenPayload,
  RefundRequest,
  RefundedPayload,
  PlanVersionPayload,
  PostChargesRequest,
  OfficeProviderPayload,
  OutreachStopSetPayload,
  PersonDetailsSetPayload,
  PredeterminationRecordedPayload,
  PredeterminationRequestRecordedPayload,
  PredeterminationRequiredPayload,
  ProviderOfRecordSetPayload,
  PatientReferralSetPayload,
  ConsultReportSentPayload,
  CreateOutgoingReferralRequest,
  FileSpecialistReportRequest,
  IncomingReferralCreatedPayload,
  IncomingReferralPayload,
  RecordBundlePayload,
  OutgoingReferralCreatedPayload,
  OutgoingReferralPayload,
  OutgoingReferralUpdatedPayload,
  RecordIncomingReferralRequest,
  ReferralProviderPayload,
  ReferralProviderSetPayload,
  SendConsultReportRequest,
  SetReferralProviderRequest,
  UpdateOutgoingReferralStatusRequest,
  RecallContactRecordedPayload,
  RecallPlanSetPayload,
  RecordRecallContactRequest,
  ReferralSourcePayload,
  ReferralSourceSetPayload,
  RecordVerificationRequest,
  SetPersonDetailsRequest,
  SetOutreachStopRequest,
  SetCommunicationPreferenceRequest,
  SetMarketingConsentRequest,
  SetPatientReferralRequest,
  SetProviderOfRecordRequest,
  SetTreatmentFollowUpOwnerRequest,
  StaffPayload,
  TreatmentFollowUpOwnerSetPayload,
  SetReferralSourceRequest,
  SetRecallPlanRequest,
  SetUpPaymentPlanRequest,
  VerificationRecordedPayload,
  ProcedureCodeCatalogPayload,
  ProcedureCodeSummaryPayload,
  RecordPredeterminationRequest,
  RequestPredeterminationRequest,
  RegisterPatientRequest,
  RegisteredPatientPayload,
  RegistrationPayload,
  ReportIndexEntryPayload,
  ReportPayload,
  EntryReversedPayload,
  ReverseEntryRequest,
  SecondFactorChallengePayload,
  SecondFactorEnrolledPayload,
  SecondFactorSetupPayload,
  SessionEndedPayload,
  SessionPayload,
  SetFeeRequest,
  SetIdleLockRequest,
  TakePaymentRequest,
  UnappliedPayload,
  UnapplyRequest,
  ApplyCreditRequest,
  CreditAppliedPayload,
  UndoAppointmentEventRequest,
  UserChangeRequest,
  UserPayload,
} from './types';
import { noteServerNow } from '../time.ts';

export type ApiFailure =
  | ErrorPayload
  | SlotConflictPayload
  | ReplacementStillBookedPayload
  | EobDisplacesPayload
  | BalanceBillingBlockedPayload
  | PredeterminationRequiredPayload
  | CloseBlockedPayload
  | PerioSiteConflictPayload;

export const REQUEST_FAILED = 'request_failed';

const RESERVATION_ROLES = new Set<ReservationRolePayload>([
  'operatory',
  'dentist',
  'hygienist',
  'patient',
]);

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly body: ApiFailure;
  readonly candidates: readonly DuplicateCandidatePayload[];

  constructor(status: number, code: string, body?: ApiFailure, candidates: readonly DuplicateCandidatePayload[] = []) {
    super(code);
    this.status = status;
    this.code = code;
    this.body = body ?? { error: code, message: null };
    this.candidates = candidates;
  }
}

export function isUnreadableAnswer(error: unknown): boolean {
  return error instanceof ApiError && error.code === REQUEST_FAILED && error.status >= 200 && error.status < 300;
}

function readMessage(value: unknown): string | null {
  return typeof value === 'string' ? value : null;
}

function readText(value: unknown): string | null {
  return typeof value === 'string' && value !== '' ? value : null;
}

export function readApiFailure(payload: unknown): ApiFailure {
  if (typeof payload !== 'object' || payload === null) return { error: 'request_failed', message: null };
  const record = payload as {
    error?: unknown;
    message?: unknown;
    conflicts?: unknown;
    role?: unknown;
    override_allowed?: unknown;
    other_office_id?: unknown;
    other_office_name?: unknown;
    travel_minutes?: unknown;
    travel_required?: unknown;
    displaced_cents?: unknown;
    code?: unknown;
    contracted_allowed_cents?: unknown;
    attempted_cents?: unknown;
    planned_total_cents?: unknown;
    threshold_cents?: unknown;
    overridable?: unknown;
    blockers?: unknown;
    date?: unknown;
    starts_local?: unknown;
    ends_local?: unknown;
    tooth?: unknown;
    site?: unknown;
    committed_depth_mm?: unknown;
    attempted_depth_mm?: unknown;
    current_revision?: unknown;
  };
  const error = typeof record.error === 'string' && record.error !== '' ? record.error : 'request_failed';
  const message = readMessage(record.message);
  if (error === 'close_blocked' && Array.isArray(record.blockers)) {
    return { error, message: message ?? '', override_allowed: record.override_allowed === true, blockers: record.blockers };
  }
  if (!Array.isArray(record.conflicts)) {
    const date = readText(record.date);
    const startsLocal = readText(record.starts_local);
    const endsLocal = readText(record.ends_local);
    if (date != null && startsLocal != null && endsLocal != null) {
      return { error, message, date, starts_local: startsLocal, ends_local: endsLocal };
    }
    if (typeof record.displaced_cents === 'number' && message !== null) {
      return { error, message, displaced_cents: record.displaced_cents };
    }
    if (
      error === 'balance_billing_blocked' &&
      message !== null &&
      typeof record.code === 'string' &&
      typeof record.contracted_allowed_cents === 'number' &&
      typeof record.attempted_cents === 'number' &&
      typeof record.overridable === 'boolean'
    ) {
      return {
        error,
        message,
        code: record.code,
        contracted_allowed_cents: record.contracted_allowed_cents,
        attempted_cents: record.attempted_cents,
        overridable: record.overridable,
      };
    }
    if (
      error === 'predetermination_required' &&
      message !== null &&
      typeof record.planned_total_cents === 'number' &&
      typeof record.threshold_cents === 'number' &&
      typeof record.overridable === 'boolean'
    ) {
      return {
        error,
        message,
        planned_total_cents: record.planned_total_cents,
        threshold_cents: record.threshold_cents,
        overridable: record.overridable,
      };
    }
    if (
      error === 'perio_site_conflict' &&
      message !== null &&
      typeof record.tooth === 'number' &&
      typeof record.site === 'string' &&
      typeof record.current_revision === 'number'
    ) {
      return {
        error,
        message,
        tooth: record.tooth,
        site: record.site as PerioSitePayload,
        committed_depth_mm: typeof record.committed_depth_mm === 'number' ? record.committed_depth_mm : null,
        attempted_depth_mm: typeof record.attempted_depth_mm === 'number' ? record.attempted_depth_mm : null,
        current_revision: record.current_revision,
      };
    }
    return { error, message };
  }
  const conflicts: ReservationConflictPayload[] = [];
  for (const item of record.conflicts) {
    if (typeof item !== 'object' || item === null) continue;
    const conflict = item as {
      role?: unknown;
      appointment_id?: unknown;
      patient_name?: unknown;
      starts_local?: unknown;
      ends_local?: unknown;
      office_id?: unknown;
    };
    if (typeof conflict.role !== 'string' || !RESERVATION_ROLES.has(conflict.role as ReservationRolePayload)) {
      continue;
    }
    const appointmentId =
      conflict.appointment_id === null || typeof conflict.appointment_id === 'string'
        ? conflict.appointment_id
        : null;
    conflicts.push({
      role: conflict.role as ReservationRolePayload,
      appointment_id: appointmentId,
      patient_name: readText(conflict.patient_name),
      starts_local: readText(conflict.starts_local),
      ends_local: readText(conflict.ends_local),
      office_id: readText(conflict.office_id),
    });
  }
  const role =
    typeof record.role === 'string' && RESERVATION_ROLES.has(record.role as ReservationRolePayload)
      ? record.role as ReservationRolePayload
      : undefined;
  const otherOfficeId = readText(record.other_office_id);
  const otherOfficeName = readText(record.other_office_name);
  const travelMinutes = typeof record.travel_minutes === 'number' ? record.travel_minutes : undefined;
  const travelRequired = typeof record.travel_required === 'boolean' ? record.travel_required : undefined;
  return {
    error,
    message,
    conflicts,
    ...(role === undefined ? {} : { role }),
    override_allowed: record.override_allowed === true,
    ...(otherOfficeId === undefined ? {} : { other_office_id: otherOfficeId }),
    ...(otherOfficeName === undefined ? {} : { other_office_name: otherOfficeName }),
    ...(travelMinutes === undefined ? {} : { travel_minutes: travelMinutes }),
    ...(travelRequired === undefined ? {} : { travel_required: travelRequired }),
  };
}

function readCandidates(payload: unknown): DuplicateCandidatePayload[] {
  const list = (payload as { candidates?: unknown } | null)?.candidates;
  return Array.isArray(list) ? (list as DuplicateCandidatePayload[]) : [];
}

export async function apiErrorFrom(response: Response): Promise<ApiError> {
  let payload: unknown = null;
  try {
    payload = await response.json();
  } catch {
    payload = null;
  }
  const body = readApiFailure(payload);
  return new ApiError(response.status, body.error, body, readCandidates(payload));
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(path, {
    credentials: 'same-origin',
    ...init,
    headers: { 'content-type': 'application/json', ...init?.headers },
  });
  if (!response.ok) throw await apiErrorFrom(response);
  try {
    return (await response.json()) as T;
  } catch {
    throw new ApiError(response.status, REQUEST_FAILED);
  }
}

export function readMode(): Promise<ModePayload> {
  return request<ModePayload>('/api/mode');
}

async function sessionRequest(init?: RequestInit): Promise<SessionPayload> {
  const session = await request<SessionPayload>('/api/session', init);
  noteServerNow(session.server_now);
  return session;
}

export type CredentialsSignInResult =
  | { kind: 'session'; session: SessionPayload }
  | { kind: 'challenge'; challengeId: string };

export async function signInWithCredentials(
  login: string,
  password: string,
): Promise<CredentialsSignInResult> {
  const response = await fetch('/api/session', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ login, password }),
  });
  if (!response.ok) throw await apiErrorFrom(response);
  if (response.status === 202) {
    const body = (await response.json()) as SecondFactorChallengePayload;
    return { kind: 'challenge', challengeId: body.challenge_id };
  }
  const session = (await response.json()) as SessionPayload;
  noteServerNow(session.server_now);
  return { kind: 'session', session };
}

export async function verifySecondFactor(
  challengeId: string,
  code: string,
): Promise<SessionPayload> {
  const session = await request<SessionPayload>('/api/session/second-factor', {
    method: 'POST',
    body: JSON.stringify({ challenge_id: challengeId, code }),
  });
  noteServerNow(session.server_now);
  return session;
}

export function startSecondFactor(): Promise<SecondFactorSetupPayload> {
  return request<SecondFactorSetupPayload>('/api/me/second-factor/start', {
    method: 'POST',
  });
}

export function enrollSecondFactor(
  body: EnrollSecondFactorRequest,
): Promise<SecondFactorEnrolledPayload> {
  return request<SecondFactorEnrolledPayload>('/api/me/second-factor', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function signIn(userId: string): Promise<SessionPayload> {
  return sessionRequest({
    method: 'POST',
    body: JSON.stringify({ user_id: userId }),
  });
}

export async function signOut(): Promise<void> {
  await fetch('/api/session', { method: 'DELETE', credentials: 'same-origin' });
}

export function readSession(): Promise<SessionPayload> {
  return sessionRequest();
}

export async function lockSession(): Promise<void> {
  const response = await fetch('/api/session/lock', {
    method: 'POST',
    credentials: 'same-origin',
  });
  if (!response.ok) throw await apiErrorFrom(response);
}

export async function unlockSession(password: string): Promise<SessionPayload> {
  const session = await request<SessionPayload>('/api/session/unlock', {
    method: 'POST',
    body: JSON.stringify({ password }),
  });
  noteServerNow(session.server_now);
  return session;
}

export function setIdleLockMinutes(body: SetIdleLockRequest): Promise<IdleLockPayload> {
  return request<IdleLockPayload>('/api/practice/idle-lock', {
    method: 'PUT',
    body: JSON.stringify(body),
  });
}

export function listOffices(): Promise<OfficePayload[]> {
  return request<OfficePayload[]>('/api/offices');
}

export function listLabs(): Promise<LabPayload[]> {
  return request<LabPayload[]>('/api/labs');
}

export function setLab(body: SetLabRequest): Promise<LabSetPayload> {
  return request<LabSetPayload>('/api/labs', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function readPermissions(officeId: string): Promise<PermissionsPayload> {
  const query = new URLSearchParams({ office_id: officeId });
  return request<PermissionsPayload>(`/api/permissions?${query.toString()}`);
}

export function openBreakGlass(
  patientId: string,
  body: OpenBreakglassRequest,
): Promise<BreakglassWindowPayload> {
  return request<BreakglassWindowPayload>(`/api/patients/${encodeURIComponent(patientId)}/break-glass`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function readBreakglassReviews(): Promise<BreakglassReviewPayload[]> {
  return request<BreakglassReviewPayload[]>('/api/break-glass/reviews');
}

export function reviewBreakglass(useId: string, body: ReviewBreakglassRequest): Promise<BreakglassReviewedPayload> {
  return request<BreakglassReviewedPayload>(`/api/break-glass/${encodeURIComponent(useId)}/review`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function undoBreakglassReview(useId: string, body: UndoBreakglassReviewRequest): Promise<BreakglassReviewedPayload> {
  return request<BreakglassReviewedPayload>(`/api/break-glass/${encodeURIComponent(useId)}/review/undo`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function searchPeople(
  q: string,
  limit?: number,
): Promise<PeopleMatchPayload[]> {
  const query = new URLSearchParams({ q });
  if (limit !== undefined) {
    query.set('limit', String(limit));
  }
  return request<PeopleMatchPayload[]>(`/api/people?${query.toString()}`);
}

export function searchPersons(q: string, limit?: number): Promise<PersonHitPayload[]> {
  const query = new URLSearchParams({ q });
  if (limit !== undefined) query.set('limit', String(limit));
  return request<PersonHitPayload[]>(`/api/persons?${query.toString()}`);
}

export function registerPatient(body: RegisterPatientRequest): Promise<RegisteredPatientPayload> {
  return request<RegisteredPatientPayload>('/api/patients', { method: 'POST', body: JSON.stringify(body) });
}

export function createPerson(body: CreatePersonRequest): Promise<CreatedPersonPayload> {
  return request<CreatedPersonPayload>('/api/people', { method: 'POST', body: JSON.stringify(body) });
}

export function listInsurancePlans(): Promise<InsurancePlanPayload[]> {
  return request<InsurancePlanPayload[]>('/api/insurance-plans');
}

export type CoverageOrderSuggestionQuery = {
  insurance_plan_id: string;
  subscriber_person_id: string;
  subscriber_relationship: SubscriberRelationshipPayload;
  effective_from: string;
};

export function suggestCoverageOrder(
  patientId: string,
  query: CoverageOrderSuggestionQuery,
): Promise<CoverageOrderSuggestionPayload> {
  const params = new URLSearchParams({
    insurance_plan_id: query.insurance_plan_id,
    subscriber_person_id: query.subscriber_person_id,
    subscriber_relationship: query.subscriber_relationship,
    effective_from: query.effective_from,
  });
  return request<CoverageOrderSuggestionPayload>(
    `/api/patients/${encodeURIComponent(patientId)}/coverage-order-suggestion?${params.toString()}`,
  );
}

export function addCoverage(patientId: string, body: AddCoverageRequest): Promise<CoverageAddedPayload> {
  return request<CoverageAddedPayload>(`/api/patients/${encodeURIComponent(patientId)}/coverage`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function unfiledCardFiles(patientId: string): Promise<string[]> {
  return request<string[]>(`/api/patients/${encodeURIComponent(patientId)}/coverage-cards/files`);
}

export function scanInsuranceCard(
  patientId: string,
  body: ScanInsuranceCardRequest,
): Promise<ScannedCoverageCardPayload> {
  return request<ScannedCoverageCardPayload>(
    `/api/patients/${encodeURIComponent(patientId)}/coverage-cards`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function recordVerification(
  patientId: string,
  coverageId: string,
  body: RecordVerificationRequest,
): Promise<VerificationRecordedPayload> {
  return request<VerificationRecordedPayload>(
    `/api/patients/${encodeURIComponent(patientId)}/coverage/${encodeURIComponent(coverageId)}/verifications`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function correctAccumulator(
  patientId: string,
  coverageId: string,
  body: CorrectAccumulatorRequest,
): Promise<AccumulatorCorrectionPayload> {
  return request<AccumulatorCorrectionPayload>(
    `/api/patients/${encodeURIComponent(patientId)}/coverages/${encodeURIComponent(coverageId)}/accumulator-corrections`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function recordPredetermination(patientId: string, body: RecordPredeterminationRequest): Promise<PredeterminationRecordedPayload> {
  return request<PredeterminationRecordedPayload>(`/api/patients/${encodeURIComponent(patientId)}/predeterminations`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function requestPredetermination(
  patientId: string,
  body: RequestPredeterminationRequest,
): Promise<PredeterminationRequestRecordedPayload> {
  return request<PredeterminationRequestRecordedPayload>(
    `/api/patients/${encodeURIComponent(patientId)}/predetermination-requests`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function setPersonDetails(patientId: string, body: SetPersonDetailsRequest): Promise<PersonDetailsSetPayload> {
  return request<PersonDetailsSetPayload>(`/api/patients/${encodeURIComponent(patientId)}/details`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function setProviderOfRecord(patientId: string, body: SetProviderOfRecordRequest): Promise<ProviderOfRecordSetPayload> {
  return request<ProviderOfRecordSetPayload>(`/api/patients/${encodeURIComponent(patientId)}/provider-of-record`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function setTreatmentFollowUpOwner(
  patientId: string,
  body: SetTreatmentFollowUpOwnerRequest,
): Promise<TreatmentFollowUpOwnerSetPayload> {
  return request<TreatmentFollowUpOwnerSetPayload>(
    `/api/patients/${encodeURIComponent(patientId)}/treatment-follow-up-owner`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function listStaff(): Promise<StaffPayload[]> {
  return request<StaffPayload[]>('/api/staff');
}

export function listReportProcedureCodes(): Promise<ProcedureCodeSummaryPayload[]> {
  return request<ProcedureCodeSummaryPayload[]>('/api/report-procedure-codes');
}

export function setRecallPlan(patientId: string, body: SetRecallPlanRequest): Promise<RecallPlanSetPayload> {
  return request<RecallPlanSetPayload>(`/api/patients/${encodeURIComponent(patientId)}/recall-plan`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function setOutreachStop(patientId: string, body: SetOutreachStopRequest): Promise<OutreachStopSetPayload> {
  return request<OutreachStopSetPayload>(`/api/patients/${encodeURIComponent(patientId)}/outreach-stop`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function setCommunicationPreference(
  patientId: string,
  body: SetCommunicationPreferenceRequest,
): Promise<CommunicationPreferencePayload> {
  return request<CommunicationPreferencePayload>(
    `/api/patients/${encodeURIComponent(patientId)}/communication-preference`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function setMarketingConsent(
  patientId: string,
  body: SetMarketingConsentRequest,
): Promise<MarketingConsentPayload> {
  return request<MarketingConsentPayload>(
    `/api/patients/${encodeURIComponent(patientId)}/marketing-consent`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function recordRecallContact(patientId: string, body: RecordRecallContactRequest): Promise<RecallContactRecordedPayload> {
  return request<RecallContactRecordedPayload>(`/api/patients/${encodeURIComponent(patientId)}/recall-contacts`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function convertLabCaseToTryIn(labCaseId: string, body: ConvertLabCaseTryInRequest): Promise<LabCaseTryInPayload> {
  return request<LabCaseTryInPayload>(`/api/lab-cases/${encodeURIComponent(labCaseId)}/try-in`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function recordLabCasePatientContact(
  labCaseId: string,
  body: RecordLabCaseContactRequest,
): Promise<LabCaseContactRecordedPayload> {
  return request<LabCaseContactRecordedPayload>(`/api/lab-cases/${encodeURIComponent(labCaseId)}/patient-contacts`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function setPatientReferral(patientId: string, body: SetPatientReferralRequest): Promise<PatientReferralSetPayload> {
  return request<PatientReferralSetPayload>(`/api/patients/${encodeURIComponent(patientId)}/referral`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function listReferralSources(): Promise<ReferralSourcePayload[]> {
  return request<ReferralSourcePayload[]>('/api/referral-sources');
}

export function setReferralSource(body: SetReferralSourceRequest): Promise<ReferralSourceSetPayload> {
  return request<ReferralSourceSetPayload>('/api/referral-sources', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function listOfficeProviders(officeId: string): Promise<OfficeProviderPayload[]> {
  const query = new URLSearchParams({ office_id: officeId });
  return request<OfficeProviderPayload[]>(`/api/providers?${query.toString()}`);
}

export function readRegistration(patientId: string): Promise<RegistrationPayload> {
  return request<RegistrationPayload>(`/api/patients/${encodeURIComponent(patientId)}/registration`);
}

export function readLedger(patientId: string): Promise<LedgerPayload> {
  return request<LedgerPayload>(`/api/patients/${encodeURIComponent(patientId)}/ledger`);
}

export function readFamilyStatement(patientId: string, through?: string): Promise<FamilyStatementPayload> {
  const query = through === undefined ? '' : `?${new URLSearchParams({ through }).toString()}`;
  return request<FamilyStatementPayload>(`/api/patients/${encodeURIComponent(patientId)}/family-statement${query}`);
}

export function readMembership(patientId: string): Promise<PatientMembershipPayload> {
  return request<PatientMembershipPayload>(`/api/patients/${encodeURIComponent(patientId)}/membership`);
}

export function enrolMembership(
  patientId: string,
  body: EnrolMembershipRequest,
): Promise<EnrolledMembershipPayload> {
  return request<EnrolledMembershipPayload>(
    `/api/patients/${encodeURIComponent(patientId)}/memberships`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function readClaims(patientId: string): Promise<PatientClaimsPayload> {
  return request<PatientClaimsPayload>(`/api/patients/${encodeURIComponent(patientId)}/claims`);
}

export function readAttachableDocuments(patientId: string): Promise<AttachableDocumentPayload[]> {
  return request<AttachableDocumentPayload[]>(`/api/patients/${encodeURIComponent(patientId)}/claims/attachable-documents`);
}

export function createClaim(patientId: string, body: CreateClaimRequest): Promise<ClaimCreatedPayload> {
  return request<ClaimCreatedPayload>(`/api/patients/${encodeURIComponent(patientId)}/claims`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function attachClaimDocuments(claimId: string, body: AttachClaimDocumentsRequest): Promise<ClaimEventPayload> {
  return request<ClaimEventPayload>(`/api/claims/${encodeURIComponent(claimId)}/attachments`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function submitClaim(claimId: string, body: SubmitClaimRequest): Promise<ClaimEventPayload> {
  return request<ClaimEventPayload>(`/api/claims/${encodeURIComponent(claimId)}/submit`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function postEob(claimId: string, body: PostEobRequest): Promise<EobPostedPayload> {
  return request<EobPostedPayload>(`/api/claims/${encodeURIComponent(claimId)}/eob`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function importRemittance(body: ImportRemittanceRequest): Promise<ImportedRemittancesPayload> {
  return request<ImportedRemittancesPayload>('/api/remittances', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function postRecoupment(claimId: string, body: RecoupmentRequest): Promise<RecoupmentPostedPayload> {
  return request<RecoupmentPostedPayload>(`/api/claims/${encodeURIComponent(claimId)}/recoupments`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function unpostPayment(claimId: string, body: UnpostPaymentRequest): Promise<UnpostedPaymentPayload> {
  return request<UnpostedPaymentPayload>(`/api/claims/${encodeURIComponent(claimId)}/unpost-payment`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function closeClaim(claimId: string, body: ClaimActionRequest): Promise<ClaimEventPayload> {
  return request<ClaimEventPayload>(`/api/claims/${encodeURIComponent(claimId)}/close`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function rejectClaim(claimId: string, body: RejectClaimRequest): Promise<ClaimEventPayload> {
  return request<ClaimEventPayload>(`/api/claims/${encodeURIComponent(claimId)}/reject`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function denyClaim(claimId: string, body: DenyClaimRequest): Promise<ClaimEventPayload> {
  return request<ClaimEventPayload>(`/api/claims/${encodeURIComponent(claimId)}/deny`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function discardClaim(claimId: string, body: ClaimActionRequest): Promise<ClaimEventPayload> {
  return request<ClaimEventPayload>(`/api/claims/${encodeURIComponent(claimId)}/discard`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function replaceClaim(claimId: string, body: ClaimActionRequest): Promise<ClaimCreatedPayload> {
  return request<ClaimCreatedPayload>(`/api/claims/${encodeURIComponent(claimId)}/replace`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function postCharges(patientId: string, body: PostChargesRequest): Promise<ChargesPostedPayload> {
  return request<ChargesPostedPayload>(`/api/patients/${encodeURIComponent(patientId)}/charges`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function takePayment(patientId: string, body: TakePaymentRequest): Promise<PaymentTakenPayload> {
  return request<PaymentTakenPayload>(`/api/patients/${encodeURIComponent(patientId)}/receipts`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function refundReceipt(receiptId: string, body: RefundRequest): Promise<RefundedPayload> {
  return request<RefundedPayload>(`/api/receipts/${encodeURIComponent(receiptId)}/refund`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function reverseEntry(entryId: string, body: ReverseEntryRequest): Promise<EntryReversedPayload> {
  return request<EntryReversedPayload>(`/api/journal-entries/${encodeURIComponent(entryId)}/reverse`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function setUpPaymentPlan(patientId: string, body: SetUpPaymentPlanRequest): Promise<PaymentPlanIdPayload> {
  return request<PaymentPlanIdPayload>(`/api/patients/${encodeURIComponent(patientId)}/payment-plans`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function endPaymentPlan(planId: string, body: EndPaymentPlanRequest): Promise<PaymentPlanIdPayload> {
  return request<PaymentPlanIdPayload>(`/api/payment-plans/${encodeURIComponent(planId)}/end`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function applyCredit(patientId: string, body: ApplyCreditRequest): Promise<CreditAppliedPayload> {
  return request<CreditAppliedPayload>(`/api/patients/${encodeURIComponent(patientId)}/credit/apply`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function unapplyAllocation(allocationId: string, body: UnapplyRequest): Promise<UnappliedPayload> {
  return request<UnappliedPayload>(`/api/allocations/${encodeURIComponent(allocationId)}/unapply`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function readPatient(patientId: string): Promise<PatientPayload> {
  return request<PatientPayload>(`/api/patients/${encodeURIComponent(patientId)}`);
}

export function readPatientForms(patientId: string): Promise<PatientFormsPayload> {
  return request<PatientFormsPayload>(`/api/patients/${encodeURIComponent(patientId)}/forms`);
}

export function unfiledFormFiles(patientId: string): Promise<string[]> {
  return request<string[]>(`/api/patients/${encodeURIComponent(patientId)}/forms/files`);
}

export function fileSignedForm(
  patientId: string,
  body: FileSignedFormRequest,
): Promise<FiledFormPayload> {
  return request<FiledFormPayload>(`/api/patients/${encodeURIComponent(patientId)}/forms`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function recordHipaaRefusal(
  patientId: string,
  body: RecordHipaaRefusalRequest,
): Promise<RecordedHipaaRefusalPayload> {
  return request<RecordedHipaaRefusalPayload>(
    `/api/patients/${encodeURIComponent(patientId)}/forms/hipaa-refusal`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function readTodaysVisit(chartId: string): Promise<ChartVisitPayload | null> {
  return request<ChartVisitPayload | null>(
    `/api/charts/${encodeURIComponent(chartId)}/today-visit`,
  );
}

export function readDaySheet(officeId: string, day?: string): Promise<DaySheetPayload> {
  const query = new URLSearchParams({ office_id: officeId });
  if (day !== undefined) query.set('day', day);
  return request<DaySheetPayload>(`/api/day-sheet?${query.toString()}`);
}

export function readReportIndex(): Promise<ReportIndexEntryPayload[]> {
  return request<ReportIndexEntryPayload[]>('/api/reports');
}

export type ReportCsvPayload = {
  csv: string;
  disposition: string | null;
  rowCount: number | null;
};

export function readReport(name: string, params: Readonly<Record<string, string>>): Promise<ReportPayload> {
  const query = new URLSearchParams(params).toString();
  return request<ReportPayload>(`/api/reports/${encodeURIComponent(name)}${query === '' ? '' : `?${query}`}`);
}

export async function exportReportCsv(
  name: string,
  params: Readonly<Record<string, string>>,
): Promise<ReportCsvPayload> {
  const query = new URLSearchParams({ ...params, format: 'csv' }).toString();
  const response = await fetch(`/api/reports/${encodeURIComponent(name)}?${query}`, {
    credentials: 'same-origin',
  });
  if (!response.ok) throw await apiErrorFrom(response);
  const csv = await response.text();
  const countHeader = response.headers.get('x-export-row-count');
  const rowCount = countHeader !== null && /^\d+$/.test(countHeader) ? Number(countHeader) : null;
  return {
    csv,
    disposition: response.headers.get('content-disposition'),
    rowCount,
  };
}

export function postDeposit(body: DepositRequest): Promise<DepositedPayload> {
  return request<DepositedPayload>('/api/deposits', { method: 'POST', body: JSON.stringify(body) });
}

export function closePeriod(body: ClosePeriodRequest): Promise<PeriodClosedPayload> {
  return request<PeriodClosedPayload>('/api/close-period', { method: 'POST', body: JSON.stringify(body) });
}

export function reopenPeriod(body: ReopenPeriodRequest): Promise<PeriodClosedPayload> {
  return request<PeriodClosedPayload>('/api/reopen-period', { method: 'POST', body: JSON.stringify(body) });
}

export function listUsers(): Promise<UserPayload[]> {
  return request<UserPayload[]>('/api/users');
}

export function deactivateUser(userId: string, body: UserChangeRequest): Promise<UserPayload> {
  return request<UserPayload>(`/api/users/${encodeURIComponent(userId)}/deactivate`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function undoDeactivation(userId: string, body: UserChangeRequest): Promise<UserPayload> {
  return request<UserPayload>(`/api/users/${encodeURIComponent(userId)}/undo-deactivation`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function reactivateUser(userId: string, body: UserChangeRequest): Promise<UserPayload> {
  return request<UserPayload>(`/api/users/${encodeURIComponent(userId)}/reactivate`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function clearUserSecondFactor(
  userId: string,
  body: UserChangeRequest,
): Promise<UserPayload> {
  return request<UserPayload>(`/api/users/${encodeURIComponent(userId)}/clear-second-factor`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function listActiveSessions(): Promise<ActiveSessionPayload[]> {
  return request<ActiveSessionPayload[]>('/api/sessions');
}

export function endSession(sessionId: string, body: EndSessionRequest): Promise<SessionEndedPayload> {
  return request<SessionEndedPayload>(`/api/sessions/${encodeURIComponent(sessionId)}/end`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function readDayBook(
  officeId: string,
  date: string,
): Promise<DayBookPayload> {
  const query = new URLSearchParams({ office_id: officeId, date });
  return request<DayBookPayload>(`/api/day-book?${query.toString()}`);
}

export function readGapCandidates(
  officeId: string,
  date: string,
  operatoryId: string,
  startLocal: string,
  durationMinutes: number,
): Promise<GapCandidatePayload[]> {
  const query = new URLSearchParams({
    office_id: officeId,
    date,
    operatory_id: operatoryId,
    start_local: startLocal,
    duration_minutes: String(durationMinutes),
  });
  return request<GapCandidatePayload[]>(`/api/schedule/gap-candidates?${query.toString()}`);
}

export function readMonthOpenings(
  officeId: string,
  month: string,
): Promise<MonthOpeningsPayload> {
  const query = new URLSearchParams({ office_id: officeId, month });
  return request<MonthOpeningsPayload>(`/api/schedule/month-openings?${query.toString()}`);
}

export function readClosurePreview(officeId: string, on: string): Promise<ClosureVisitPayload[]> {
  const query = new URLSearchParams({ on });
  return request<ClosureVisitPayload[]>(
    `/api/offices/${encodeURIComponent(officeId)}/closures/preview?${query.toString()}`,
  );
}

export function closeOfficeDay(officeId: string, body: CloseOfficeDayRequest): Promise<OfficeClosedPayload> {
  return request<OfficeClosedPayload>(`/api/offices/${encodeURIComponent(officeId)}/closures`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function readRecallDue(): Promise<DueRecallPayload[]> {
  return request<DueRecallPayload[]>('/api/recall/due');
}

export function readRecallUnbooked(): Promise<DueRecallPayload[]> {
  return request<DueRecallPayload[]>('/api/recall/unbooked');
}

export function readShortNotice(): Promise<ShortNoticePayload[]> {
  return request<ShortNoticePayload[]>('/api/short-notice');
}

export function readCancelledVisits(): Promise<CancelledVisitPayload[]> {
  return request<CancelledVisitPayload[]>('/api/cancelled-visits');
}

export function rebookAppointment(
  appointmentId: string,
  body: RebookAppointmentRequest,
): Promise<BookedAppointmentPayload> {
  return request<BookedAppointmentPayload>(
    `/api/appointments/${encodeURIComponent(appointmentId)}/rebook`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function findOpenings(
  officeId: string,
  date: string,
  minutes: number,
  options?: { appointmentTypeId?: string; providerIds?: string[] },
): Promise<OpeningPayload[]> {
  const query = new URLSearchParams({
    office_id: officeId,
    date,
    minutes: String(minutes),
  });
  if (options?.appointmentTypeId) {
    query.set('appointment_type_id', options.appointmentTypeId);
  }
  for (const providerId of options?.providerIds ?? []) {
    query.append('provider_id', providerId);
  }
  return request<OpeningPayload[]>(`/api/openings?${query.toString()}`);
}

export function listAppointmentTypes(
  officeId: string,
): Promise<BookingAppointmentTypePayload[]> {
  const query = new URLSearchParams({ office_id: officeId });
  return request<BookingAppointmentTypePayload[]>(
    `/api/appointment-types?${query.toString()}`,
  );
}

export function bookingProviders(
  officeId: string,
  date: string,
  appointmentTypeId: string,
  patientId: string,
): Promise<BookingProvidersPayload> {
  const query = new URLSearchParams({
    office_id: officeId,
    date,
    appointment_type_id: appointmentTypeId,
    patient_id: patientId,
  });
  return request<BookingProvidersPayload>(
    `/api/booking-providers?${query.toString()}`,
  );
}

export function bookAppointment(
  body: BookAppointmentRequest,
): Promise<BookedAppointmentPayload> {
  return request<BookedAppointmentPayload>('/api/appointments', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function rescheduleAppointment(
  appointmentId: string,
  body: RescheduleAppointmentRequest,
): Promise<BookedAppointmentPayload> {
  return request<BookedAppointmentPayload>(
    `/api/appointments/${encodeURIComponent(appointmentId)}/reschedule`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function shiftProviderDay(
  appointmentId: string,
  body: ShiftProviderDayRequest,
): Promise<ShiftedDayPayload> {
  return request<ShiftedDayPayload>(
    `/api/appointments/${encodeURIComponent(appointmentId)}/shift`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function getGoodFaithEstimate(appointmentId: string): Promise<GoodFaithReadPayload> {
  return request<GoodFaithReadPayload>(`/api/appointments/${encodeURIComponent(appointmentId)}/good-faith-estimate`);
}

export function giveGoodFaithEstimate(
  appointmentId: string,
  body: GiveGoodFaithEstimateRequest,
): Promise<GoodFaithCopyPayload> {
  return request<GoodFaithCopyPayload>(`/api/appointments/${encodeURIComponent(appointmentId)}/good-faith-estimate`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function checkMove(
  appointmentId: string,
  body: Omit<RescheduleAppointmentRequest, 'idempotency_key' | 'double_booking_override'>,
): Promise<MoveCheckPayload> {
  const query = new URLSearchParams({
    starts_local: body.starts_local,
    minutes: String(body.minutes),
    operatory_id: body.operatory_id,
    provider_id: body.provider_id,
  });
  if (body.exam_dentist_id !== null) {
    query.set('exam_dentist_id', body.exam_dentist_id);
  }
  return request<MoveCheckPayload>(
    `/api/appointments/${encodeURIComponent(appointmentId)}/move-check?${query.toString()}`,
  );
}

export function bookingOpenings(
  officeId: string,
  appointmentTypeId: string,
  patientId: string,
  minutes: number,
  from: string,
  through: string,
  provider: string,
  examDentist?: string,
  appointmentId?: string,
): Promise<BookingOpeningsPayload> {
  const query = new URLSearchParams({
    office_id: officeId,
    appointment_type_id: appointmentTypeId,
    patient_id: patientId,
    minutes: String(minutes),
    from,
    ...(through === '' ? {} : { through }),
    provider,
  });
  if (examDentist !== undefined) {
    query.set('exam_dentist', examDentist);
  }
  if (appointmentId !== undefined) {
    query.set('appointment_id', appointmentId);
  }
  return request<BookingOpeningsPayload>(
    `/api/booking-openings?${query.toString()}`,
  );
}

export function latestPlanVersion(chartId: string): Promise<PlanVersionPayload> {
  return request<PlanVersionPayload>(
    `/api/charts/${encodeURIComponent(chartId)}/plan-version`,
  );
}

export function chartSummary(chartId: string, deciding: readonly string[] = []): Promise<ChartSummaryPayload> {
  const query = deciding.length === 0 ? '' : `?deciding=${deciding.map(encodeURIComponent).join(',')}`;
  return request<ChartSummaryPayload>(`/api/charts/${encodeURIComponent(chartId)}/summary${query}`);
}

export function getChartEstimate(chartId: string): Promise<ChartEstimatePayload> {
  return request<ChartEstimatePayload>(`/api/charts/${encodeURIComponent(chartId)}/estimate`);
}

export function bookablePlanItems(
  chartId: string,
  officeId: string,
): Promise<BookablePlanItemPayload[]> {
  const query = new URLSearchParams({ office_id: officeId });
  return request<BookablePlanItemPayload[]>(
    `/api/charts/${encodeURIComponent(chartId)}/bookable-plan-items?${query.toString()}`,
  );
}

export function bookingHistory(
  chartId: string,
  officeId: string,
): Promise<BookingHistoryPayload> {
  const query = new URLSearchParams({ office_id: officeId });
  return request<BookingHistoryPayload>(
    `/api/charts/${encodeURIComponent(chartId)}/booking-history?${query.toString()}`,
  );
}

export function chartHeader(chartId: string): Promise<ChartHeaderPayload> {
  return request<ChartHeaderPayload>(`/api/charts/${encodeURIComponent(chartId)}/header`);
}

export function readChartState(
  chartId: string,
  planVersionId: string | null,
): Promise<ChartStatePayload> {
  const path = `/api/charts/${encodeURIComponent(chartId)}/state`;
  if (planVersionId === null) return request<ChartStatePayload>(path);
  const query = new URLSearchParams({
    plan_version_id: planVersionId,
    plan_view: 'current',
  });
  return request<ChartStatePayload>(`${path}?${query.toString()}`);
}

export function readCurrentPerio(chartId: string): Promise<PerioExamPayload | null> {
  return request<PerioExamPayload | null>(
    `/api/charts/${encodeURIComponent(chartId)}/perio`,
  );
}

export function decideSrpRecommendation(
  chartId: string,
  examId: string,
  body: DecideSrpRecommendationRequest,
): Promise<SrpDecisionOutcomePayload> {
  return request<SrpDecisionOutcomePayload>(
    `/api/charts/${encodeURIComponent(chartId)}/perio/exams/${encodeURIComponent(examId)}/srp-decisions`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function readPerioExams(chartId: string, on: string): Promise<PerioExamSummaryPayload[]> {
  return request<PerioExamSummaryPayload[]>(
    `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${encodeURIComponent(on)}`,
  );
}

export function readPerioExam(chartId: string, examId: string): Promise<PerioExamPayload> {
  return request<PerioExamPayload>(
    `/api/charts/${encodeURIComponent(chartId)}/perio/exams/${encodeURIComponent(examId)}`,
  );
}

export function readPerioComparison(chartId: string, examId: string): Promise<PerioComparisonPayload> {
  return request<PerioComparisonPayload>(
    `/api/charts/${encodeURIComponent(chartId)}/perio/exams/${encodeURIComponent(examId)}/comparison`,
  );
}

export function exportPerioExam(chartId: string, examId: string): Promise<PerioExamExportPayload> {
  return request<PerioExamExportPayload>(
    `/api/charts/${encodeURIComponent(chartId)}/perio/exams/${encodeURIComponent(examId)}/export`,
  );
}

export function readPerioVersions(chartId: string, examId: string): Promise<PerioExamVersionsPayload> {
  return request<PerioExamVersionsPayload>(
    `/api/charts/${encodeURIComponent(chartId)}/perio/exams/${encodeURIComponent(examId)}/versions`,
  );
}

export function recordPerioSurfaceRecession(
  chartId: string,
  body: RecordPerioSurfaceRecessionRequest,
): Promise<RecordPerioSurfaceRecessionResponse> {
  return request<RecordPerioSurfaceRecessionResponse>(
    `/api/charts/${encodeURIComponent(chartId)}/perio/surface-recession`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function readStagingEvidence(chartId: string): Promise<StagingEvidencePayload | null> {
  return request<StagingEvidencePayload | null>(
    `/api/charts/${encodeURIComponent(chartId)}/perio/staging-evidence`,
  );
}

export async function recordPerioPrint(chartId: string): Promise<void> {
  const response = await fetch(`/api/charts/${encodeURIComponent(chartId)}/perio/print`, {
    method: 'POST',
    credentials: 'same-origin',
  });
  if (!response.ok) throw await apiErrorFrom(response);
}

export function readChartStateAsOf(chartId: string, asOf: string): Promise<ChartStatePayload> {
  const query = new URLSearchParams({ as_of: asOf });
  return request<ChartStatePayload>(
    `/api/charts/${encodeURIComponent(chartId)}/state?${query.toString()}`,
  );
}

export function chartStops(chartId: string): Promise<ChartStopPayload[]> {
  return request<ChartStopPayload[]>(`/api/charts/${encodeURIComponent(chartId)}/stops`);
}

export function chartNotes(chartId: string): Promise<ChartNotePayload[]> {
  return request<ChartNotePayload[]>(`/api/charts/${encodeURIComponent(chartId)}/notes`);
}

export function chartMedicalHistory(chartId: string): Promise<MedicalHistoryPayload> {
  return request<MedicalHistoryPayload>(`/api/charts/${encodeURIComponent(chartId)}/history`);
}

export function chartPrescriptions(chartId: string): Promise<PrescriptionPayload[]> {
  return request<PrescriptionPayload[]>(`/api/charts/${encodeURIComponent(chartId)}/prescriptions`);
}

export function checkPrescriptionSafety(
  chartId: string,
  body: CheckPrescriptionRequest,
): Promise<PrescriptionSafetyPayload> {
  return request<PrescriptionSafetyPayload>(
    `/api/charts/${encodeURIComponent(chartId)}/prescriptions/check`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function writePrescription(
  chartId: string,
  body: WritePrescriptionRequest,
): Promise<PrescriptionPayload> {
  return request<PrescriptionPayload>(`/api/charts/${encodeURIComponent(chartId)}/prescriptions`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function annotatePrescription(
  chartId: string,
  prescriptionId: string,
  body: AnnotatePrescriptionRequest,
): Promise<PrescriptionAnnotationPayload> {
  return request<PrescriptionAnnotationPayload>(
    `/api/charts/${encodeURIComponent(chartId)}/prescriptions/${encodeURIComponent(prescriptionId)}/annotations`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function chartDocuments(chartId: string): Promise<DocumentPayload[]> {
  return request<DocumentPayload[]>(`/api/charts/${encodeURIComponent(chartId)}/documents`);
}

export function unregisteredFiles(chartId: string): Promise<string[]> {
  return request<string[]>(`/api/charts/${encodeURIComponent(chartId)}/documents/files`);
}

export function chartEntries(chartId: string): Promise<ChartEntryPayload[]> {
  return request<ChartEntryPayload[]>(`/api/charts/${encodeURIComponent(chartId)}/entries`);
}

export function chartProcedureCodes(chartId: string): Promise<ProcedureCodeCatalogPayload> {
  return request<ProcedureCodeCatalogPayload>(
    `/api/charts/${encodeURIComponent(chartId)}/procedure-codes`,
  );
}

export function listFeeSchedules(): Promise<FeeScheduleSummaryPayload[]> {
  return request<FeeScheduleSummaryPayload[]>('/api/fee-schedules');
}

export function listProcedureCodes(): Promise<ProcedureCodeSummaryPayload[]> {
  return request<ProcedureCodeSummaryPayload[]>('/api/procedure-codes');
}

export function setFeeScheduleAmount(
  feeScheduleId: string,
  body: SetFeeRequest,
): Promise<FeeSetPayload> {
  return request<FeeSetPayload>(
    `/api/fee-schedules/${encodeURIComponent(feeScheduleId)}/fees`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function listProviderPlanNetworks(): Promise<ProviderPlanNetworksPayload> {
  return request<ProviderPlanNetworksPayload>('/api/provider-plan-networks');
}

export function setProviderPlanNetwork(
  body: SetProviderPlanNetworkRequest,
): Promise<ProviderPlanNetworkStatusPayload> {
  return request<ProviderPlanNetworkStatusPayload>('/api/provider-plan-networks', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function createDhmoPlan(body: CreateDhmoPlanRequest): Promise<InsurancePlanPayload> {
  return request<InsurancePlanPayload>('/api/dhmo-plans', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function chartPlannedItems(chartId: string): Promise<OpenPlannedItemPayload[]> {
  return request<OpenPlannedItemPayload[]>(
    `/api/charts/${encodeURIComponent(chartId)}/planned-items`,
  );
}

function postFlow(appointmentId: string, action: string): Promise<FlowEventPayload> {
  return request<FlowEventPayload>(
    `/api/appointments/${encodeURIComponent(appointmentId)}/${action}`,
    { method: 'POST' },
  );
}

export function markArrived(appointmentId: string): Promise<FlowEventPayload> {
  return postFlow(appointmentId, 'arrive');
}

export function seatPatient(appointmentId: string): Promise<FlowEventPayload> {
  return postFlow(appointmentId, 'seat');
}

export function checkOut(appointmentId: string): Promise<FlowEventPayload> {
  return postFlow(appointmentId, 'check-out');
}

export function confirmAppointment(appointmentId: string): Promise<FlowEventPayload> {
  return postFlow(appointmentId, 'confirm');
}

export function leaveMessage(appointmentId: string): Promise<FlowEventPayload> {
  return postFlow(appointmentId, 'left-message');
}

export function markNoShow(appointmentId: string): Promise<FlowEventPayload> {
  return postFlow(appointmentId, 'no-show');
}

export function cancelAppointment(
  appointmentId: string,
  reason?: CancelReasonPayload,
): Promise<CancelAppointmentPayload> {
  if (reason === undefined) {
    return request<CancelAppointmentPayload>(
      `/api/appointments/${encodeURIComponent(appointmentId)}/cancel`,
      { method: 'POST' },
    );
  }
  return request<CancelAppointmentPayload>(
    `/api/appointments/${encodeURIComponent(appointmentId)}/cancel`,
    { method: 'POST', body: JSON.stringify({ reason }) },
  );
}

export function readPracticePolicies(): Promise<PracticePoliciesPayload> {
  return request<PracticePoliciesPayload>('/api/practice/policies');
}

export function setPracticePolicies(
  body: SetPracticePoliciesRequest,
): Promise<PracticePoliciesPayload> {
  return request<PracticePoliciesPayload>('/api/practice/policies', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function readWaitlist(officeId: string): Promise<WaitlistBoardPayload> {
  const query = new URLSearchParams({ office_id: officeId });
  return request<WaitlistBoardPayload>(`/api/waitlist?${query.toString()}`);
}

export function addWaitlistEntry(
  body: AddWaitlistEntryRequest,
): Promise<WaitlistEntryAddedPayload> {
  return request<WaitlistEntryAddedPayload>('/api/waitlist', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function removeWaitlistEntry(
  entryId: string,
  body: WaitlistActionRequest,
): Promise<WaitlistEntryRemovedPayload> {
  return request<WaitlistEntryRemovedPayload>(
    `/api/waitlist/${encodeURIComponent(entryId)}/remove`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function acceptWaitlistOffer(
  offerId: string,
  body: WaitlistActionRequest,
): Promise<AcceptedWaitlistOfferPayload> {
  return request<AcceptedWaitlistOfferPayload>(
    `/api/waitlist/offers/${encodeURIComponent(offerId)}/accept`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function declineWaitlistOffer(
  offerId: string,
  body: WaitlistActionRequest,
): Promise<DeclinedWaitlistOfferPayload> {
  return request<DeclinedWaitlistOfferPayload>(
    `/api/waitlist/offers/${encodeURIComponent(offerId)}/decline`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function waiveLateCancelFee(
  feeId: string,
  body: WaiveLateCancelFeeRequest,
): Promise<LateCancelFeePayload> {
  return request<LateCancelFeePayload>(
    `/api/late-cancel-fees/${encodeURIComponent(feeId)}/waive`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function collectAppointmentDeposit(
  appointmentId: string,
  body: CollectDepositRequest,
): Promise<AppointmentDepositPayload> {
  return request<AppointmentDepositPayload>(
    `/api/appointments/${encodeURIComponent(appointmentId)}/deposit`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function applyAppointmentDeposit(
  appointmentId: string,
  body: ApplyDepositRequest,
): Promise<DepositAppliedPayload> {
  return request<DepositAppliedPayload>(
    `/api/appointments/${encodeURIComponent(appointmentId)}/deposit/apply`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function undoAppointmentEvent(
  appointmentId: string,
  eventId: string,
): Promise<FlowEventPayload> {
  const body: UndoAppointmentEventRequest = { event_id: eventId };
  return request<FlowEventPayload>(
    `/api/appointments/${encodeURIComponent(appointmentId)}/undo`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function runChartCommands(
  chartId: string,
  key: string,
  commands: CoreCommandPayload[],
  signal?: AbortSignal,
): Promise<ChartCommandResult> {
  const body: ChartCommandRequest = { idempotency_key: key, commands };
  return request<ChartCommandResult>(
    `/api/charts/${encodeURIComponent(chartId)}/commands`,
    { method: 'POST', body: JSON.stringify(body), signal },
  );
}

export function runChartCommand(
  chartId: string,
  key: string,
  command: CoreCommandPayload,
): Promise<ChartCommandResult> {
  return runChartCommands(chartId, key, [command]);
}

export function listReferralProviders(): Promise<ReferralProviderPayload[]> {
  return request<ReferralProviderPayload[]>('/api/referral-providers');
}

export function setReferralProvider(
  body: SetReferralProviderRequest,
): Promise<ReferralProviderSetPayload> {
  return request<ReferralProviderSetPayload>('/api/referral-providers', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function listOutgoingReferrals(chartId: string): Promise<OutgoingReferralPayload[]> {
  return request<OutgoingReferralPayload[]>(`/api/charts/${encodeURIComponent(chartId)}/referrals`);
}

export function createOutgoingReferral(
  chartId: string,
  body: CreateOutgoingReferralRequest,
): Promise<OutgoingReferralCreatedPayload> {
  return request<OutgoingReferralCreatedPayload>(
    `/api/charts/${encodeURIComponent(chartId)}/referrals`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function updateOutgoingReferralStatus(
  chartId: string,
  referralId: string,
  body: UpdateOutgoingReferralStatusRequest,
): Promise<OutgoingReferralUpdatedPayload> {
  return request<OutgoingReferralUpdatedPayload>(
    `/api/charts/${encodeURIComponent(chartId)}/referrals/${encodeURIComponent(referralId)}/status`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function fileSpecialistReport(
  chartId: string,
  referralId: string,
  body: FileSpecialistReportRequest,
): Promise<OutgoingReferralUpdatedPayload> {
  return request<OutgoingReferralUpdatedPayload>(
    `/api/charts/${encodeURIComponent(chartId)}/referrals/${encodeURIComponent(referralId)}/report`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function listIncomingReferrals(patientId: string): Promise<IncomingReferralPayload[]> {
  return request<IncomingReferralPayload[]>(
    `/api/patients/${encodeURIComponent(patientId)}/incoming-referrals`,
  );
}

export function recordIncomingReferral(
  patientId: string,
  body: RecordIncomingReferralRequest,
): Promise<IncomingReferralCreatedPayload> {
  return request<IncomingReferralCreatedPayload>(
    `/api/patients/${encodeURIComponent(patientId)}/incoming-referrals`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function sendConsultReport(
  patientId: string,
  incomingReferralId: string,
  body: SendConsultReportRequest,
): Promise<ConsultReportSentPayload> {
  return request<ConsultReportSentPayload>(
    `/api/patients/${encodeURIComponent(patientId)}/incoming-referrals/${encodeURIComponent(incomingReferralId)}/consult-report`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function exportPractice(body: PracticeExportRequest): Promise<PracticeExportPayload> {
  return request<PracticeExportPayload>('/api/practice/export', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function readRecordBundle(
  patientId: string,
  reason: string,
  procedureId?: string | null,
): Promise<RecordBundlePayload> {
  const params = new URLSearchParams({ reason });
  if (procedureId !== undefined && procedureId !== null && procedureId !== '') {
    params.set('procedure_id', procedureId);
  }
  return request<RecordBundlePayload>(
    `/api/patients/${encodeURIComponent(patientId)}/record-bundle?${params.toString()}`,
  );
}

export function readOnlineBookingRules(officeId: string): Promise<OnlineBookingRulePayload[]> {
  const query = new URLSearchParams({ office_id: officeId });
  return request<OnlineBookingRulePayload[]>(`/api/online-booking/rules?${query.toString()}`);
}

export function setOnlineBookingRule(
  body: SetOnlineBookingRuleRequest,
): Promise<OnlineBookingRulePayload> {
  return request<OnlineBookingRulePayload>('/api/online-booking/rules', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function readOnlineBookingOpenings(params: {
  office_id: string;
  from: string;
  through: string;
  appointment_type_id?: string;
  provider_id?: string;
  insurance_plan_id?: string;
  minutes?: number;
}): Promise<OnlineBookingOpeningsPayload> {
  const query = new URLSearchParams({
    office_id: params.office_id,
    from: params.from,
    through: params.through,
  });
  if (params.appointment_type_id !== undefined) {
    query.set('appointment_type_id', params.appointment_type_id);
  }
  if (params.provider_id !== undefined) {
    query.set('provider_id', params.provider_id);
  }
  if (params.insurance_plan_id !== undefined) {
    query.set('insurance_plan_id', params.insurance_plan_id);
  }
  if (params.minutes !== undefined) {
    query.set('minutes', String(params.minutes));
  }
  return request<OnlineBookingOpeningsPayload>(`/api/online-booking/openings?${query.toString()}`);
}

export function readWebIntakeRequests(officeId: string): Promise<WebIntakeRequestPayload[]> {
  const query = new URLSearchParams({ office_id: officeId });
  return request<WebIntakeRequestPayload[]>(
    `/api/online-booking/intake-requests?${query.toString()}`,
  );
}

export function readWebIntakeRequestOpenings(
  requestId: string,
  from: string,
  through: string,
  minutes?: number,
): Promise<OnlineBookingSlotPayload[]> {
  const query = new URLSearchParams({ from, through });
  if (minutes !== undefined) {
    query.set('minutes', String(minutes));
  }
  return request<OnlineBookingSlotPayload[]>(
    `/api/online-booking/intake-requests/${encodeURIComponent(requestId)}/openings?${query.toString()}`,
  );
}

export function acceptWebIntakeRequest(
  requestId: string,
  body: AcceptWebIntakeRequestBody,
): Promise<AcceptedWebIntakeRequestPayload> {
  return request<AcceptedWebIntakeRequestPayload>(
    `/api/online-booking/intake-requests/${encodeURIComponent(requestId)}/accept`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function declineWebIntakeRequest(
  requestId: string,
  body: DeclineWebIntakeRequestBody,
): Promise<WebIntakeRequestPayload> {
  return request<WebIntakeRequestPayload>(
    `/api/online-booking/intake-requests/${encodeURIComponent(requestId)}/decline`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function readTlsStatus(): Promise<TlsStatusPayload> {
  return request<TlsStatusPayload>('/api/tls/status');
}

export function listApiClients(): Promise<ApiClientPayload[]> {
  return request<ApiClientPayload[]>('/api/api-clients');
}

export function createApiClient(body: CreateApiClientRequest): Promise<CreatedApiClientPayload> {
  return request<CreatedApiClientPayload>('/api/api-clients', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function revokeApiClient(
  clientId: string,
  body: ApiClientActionRequest,
): Promise<ApiClientRevokedPayload> {
  return request<ApiClientRevokedPayload>(
    `/api/api-clients/${encodeURIComponent(clientId)}/revoke`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function listIntegrations(): Promise<IntegrationPayload[]> {
  return request<IntegrationPayload[]>('/api/integrations');
}

export function rerunIntegration(
  integrationId: string,
  body: IntegrationActionRequest,
): Promise<IntegrationRerunPayload> {
  return request<IntegrationRerunPayload>(
    `/api/integrations/${encodeURIComponent(integrationId)}/rerun`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function pauseIntegration(
  integrationId: string,
  body: IntegrationActionRequest,
): Promise<IntegrationStatePayload> {
  return request<IntegrationStatePayload>(
    `/api/integrations/${encodeURIComponent(integrationId)}/pause`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function resumeIntegration(
  integrationId: string,
  body: IntegrationActionRequest,
): Promise<IntegrationStatePayload> {
  return request<IntegrationStatePayload>(
    `/api/integrations/${encodeURIComponent(integrationId)}/resume`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function readMenuOverlay(): Promise<MenuOverlayPayload> {
  return request<MenuOverlayPayload>('/api/practice/menu-overlay');
}

export function setMenuOverlay(body: SetMenuOverlayRequest): Promise<MenuOverlayPayload> {
  return request<MenuOverlayPayload>('/api/practice/menu-overlay', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function readPerioThresholds(): Promise<PerioThresholdsPayload> {
  return request<PerioThresholdsPayload>('/api/practice/perio-thresholds');
}

export function setPerioThresholds(body: SetPerioThresholdsRequest): Promise<PerioThresholdsPayload> {
  return request<PerioThresholdsPayload>('/api/practice/perio-thresholds', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function previewPatientMerge(
  body: PreviewPatientMergeRequest,
): Promise<PatientMergePreviewPayload> {
  return request<PatientMergePreviewPayload>('/api/patients/merge/preview', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function mergePatients(body: MergePatientsRequest): Promise<PatientMergeResultPayload> {
  return request<PatientMergeResultPayload>('/api/patients/merge', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export type TaskListParams = {
  mine?: boolean;
  unassigned?: boolean;
  role_id?: string;
  office_id?: string;
  patient_id?: string;
  status?: TaskStatePayload;
  overdue_only?: boolean;
  due_on_or_before?: string;
};

export function listTasks(params: TaskListParams = {}): Promise<StaffTaskPayload[]> {
  const query = new URLSearchParams();
  if (params.mine) query.set('mine', 'true');
  if (params.unassigned) query.set('unassigned', 'true');
  if (params.role_id) query.set('role_id', params.role_id);
  if (params.office_id) query.set('office_id', params.office_id);
  if (params.patient_id) query.set('patient_id', params.patient_id);
  if (params.status) query.set('status', params.status);
  if (params.overdue_only) query.set('overdue_only', 'true');
  if (params.due_on_or_before) query.set('due_on_or_before', params.due_on_or_before);
  const qs = query.toString();
  return request<StaffTaskPayload[]>(qs ? `/api/tasks?${qs}` : '/api/tasks');
}

export function listPatientTasks(
  patientId: string,
  status?: TaskStatePayload,
): Promise<StaffTaskPayload[]> {
  const qs = status ? `?status=${encodeURIComponent(status)}` : '';
  return request<StaffTaskPayload[]>(
    `/api/patients/${encodeURIComponent(patientId)}/tasks${qs}`,
  );
}

export function readTask(taskId: string): Promise<StaffTaskDetailPayload> {
  return request<StaffTaskDetailPayload>(`/api/tasks/${encodeURIComponent(taskId)}`);
}

export function createStaffTask(body: CreateStaffTaskRequest): Promise<StaffTaskDetailPayload> {
  return request<StaffTaskDetailPayload>('/api/tasks', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function assignStaffTask(
  taskId: string,
  body: AssignStaffTaskRequest,
): Promise<StaffTaskDetailPayload> {
  return request<StaffTaskDetailPayload>(`/api/tasks/${encodeURIComponent(taskId)}/assign`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function snoozeStaffTask(
  taskId: string,
  body: SnoozeStaffTaskRequest,
): Promise<StaffTaskDetailPayload> {
  return request<StaffTaskDetailPayload>(`/api/tasks/${encodeURIComponent(taskId)}/snooze`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function reopenStaffTask(
  taskId: string,
  body: ReopenStaffTaskRequest,
): Promise<StaffTaskDetailPayload> {
  return request<StaffTaskDetailPayload>(`/api/tasks/${encodeURIComponent(taskId)}/reopen`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function completeStaffTask(
  taskId: string,
  body: CompleteStaffTaskRequest,
): Promise<StaffTaskDetailPayload> {
  return request<StaffTaskDetailPayload>(`/api/tasks/${encodeURIComponent(taskId)}/complete`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function cancelStaffTask(
  taskId: string,
  body: CancelStaffTaskRequest,
): Promise<StaffTaskDetailPayload> {
  return request<StaffTaskDetailPayload>(`/api/tasks/${encodeURIComponent(taskId)}/cancel`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export type DailyExceptionsParams = {
  office_id?: string;
  kind?: ExceptionKindPayload;
  severity?: ExceptionSeverityPayload;
};

export function readDailyExceptions(
  params: DailyExceptionsParams = {},
): Promise<DailyExceptionsFeedPayload> {
  const query = new URLSearchParams();
  if (params.office_id) query.set('office_id', params.office_id);
  if (params.kind) query.set('kind', params.kind);
  if (params.severity) query.set('severity', params.severity);
  const qs = query.toString();
  return request<DailyExceptionsFeedPayload>(
    qs ? `/api/daily-exceptions?${qs}` : '/api/daily-exceptions',
  );
}

export function readExceptionThresholds(): Promise<ExceptionThresholdPayload[]> {
  return request<ExceptionThresholdPayload[]>('/api/practice/exception-thresholds');
}

export function saveExceptionThresholds(
  body: SetExceptionThresholdsRequest,
): Promise<ExceptionThresholdPayload[]> {
  return request<ExceptionThresholdPayload[]>('/api/practice/exception-thresholds', {
    method: 'PUT',
    body: JSON.stringify(body),
  });
}

export function listSavedWorklists(): Promise<SavedWorklistPayload[]> {
  return request<SavedWorklistPayload[]>('/api/worklists/saved');
}

export function createSavedWorklist(
  body: CreateSavedWorklistRequest,
): Promise<SavedWorklistPayload> {
  return request<SavedWorklistPayload>('/api/worklists/saved', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function updateSavedWorklist(
  worklistId: string,
  body: UpdateSavedWorklistRequest,
): Promise<SavedWorklistPayload> {
  return request<SavedWorklistPayload>(`/api/worklists/saved/${encodeURIComponent(worklistId)}`, {
    method: 'PUT',
    body: JSON.stringify(body),
  });
}

export function retireSavedWorklist(
  worklistId: string,
  body: RetireSavedWorklistRequest,
): Promise<SavedWorklistPayload> {
  return request<SavedWorklistPayload>(
    `/api/worklists/saved/${encodeURIComponent(worklistId)}/retire`,
    {
      method: 'POST',
      body: JSON.stringify(body),
    },
  );
}

export function runSavedWorklist(
  worklistId: string,
  drill?: string,
): Promise<ReportPayload> {
  const qs = drill ? `?drill=${encodeURIComponent(drill)}` : '';
  return request<ReportPayload>(`/api/worklists/saved/${encodeURIComponent(worklistId)}/run${qs}`);
}

export async function exportSavedWorklistCsv(
  worklistId: string,
  drill?: string,
): Promise<ReportCsvPayload> {
  const query = new URLSearchParams({ format: 'csv' });
  if (drill) query.set('drill', drill);
  const response = await fetch(
    `/api/worklists/saved/${encodeURIComponent(worklistId)}/run?${query.toString()}`,
    { credentials: 'same-origin' },
  );
  if (!response.ok) throw await apiErrorFrom(response);
  const csv = await response.text();
  const countHeader = response.headers.get('x-export-row-count');
  const rowCount = countHeader !== null && /^\d+$/.test(countHeader) ? Number(countHeader) : null;
  return {
    csv,
    disposition: response.headers.get('content-disposition'),
    rowCount,
  };
}

export function previewWorklistBatch(
  body: PreviewWorklistBatchRequest,
): Promise<WorklistBatchPreviewPayload> {
  return request<WorklistBatchPreviewPayload>('/api/worklists/batch/preview', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function executeWorklistBatch(
  body: ExecuteWorklistBatchRequest,
): Promise<WorklistBatchResultPayload> {
  return request<WorklistBatchResultPayload>('/api/worklists/batch/execute', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function readWorklistBatchPolicy(): Promise<WorklistBatchPolicyPayload> {
  return request<WorklistBatchPolicyPayload>('/api/practice/worklist-batch-policy');
}

export function saveWorklistBatchPolicy(
  body: SetWorklistBatchPolicyRequest,
): Promise<WorklistBatchPolicyPayload> {
  return request<WorklistBatchPolicyPayload>('/api/practice/worklist-batch-policy', {
    method: 'PUT',
    body: JSON.stringify(body),
  });
}

export function listWorkflowRules(): Promise<WorkflowRulesOverviewPayload> {
  return request<WorkflowRulesOverviewPayload>('/api/workflows/rules');
}

export function createWorkflowRuleDraft(body: {
  idempotency_key: string;
  slug: string;
  name: string;
  description?: string | null;
  office_id?: string | null;
  debounce_seconds?: number;
  max_recursion_depth?: number;
  spec: WorkflowRuleSpec;
}): Promise<WorkflowRulePayload> {
  return request<WorkflowRulePayload>('/api/workflows/rules', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function listWorkflowRuleVersions(ruleId: string): Promise<WorkflowRuleVersionPayload[]> {
  return request<WorkflowRuleVersionPayload[]>(
    `/api/workflows/rules/${encodeURIComponent(ruleId)}/versions`,
  );
}

export function saveWorkflowRuleVersion(
  ruleId: string,
  body: { idempotency_key: string; spec: WorkflowRuleSpec },
): Promise<WorkflowRulePayload> {
  return request<WorkflowRulePayload>(
    `/api/workflows/rules/${encodeURIComponent(ruleId)}/versions`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function submitWorkflowRule(
  ruleId: string,
  body: { idempotency_key: string },
): Promise<WorkflowRulePayload> {
  return request<WorkflowRulePayload>(
    `/api/workflows/rules/${encodeURIComponent(ruleId)}/submit`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function activateWorkflowRule(
  ruleId: string,
  body: { idempotency_key: string; version_number?: number | null },
): Promise<WorkflowRulePayload> {
  return request<WorkflowRulePayload>(
    `/api/workflows/rules/${encodeURIComponent(ruleId)}/activate`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function pauseWorkflowRule(
  ruleId: string,
  body: { idempotency_key: string },
): Promise<WorkflowRulePayload> {
  return request<WorkflowRulePayload>(
    `/api/workflows/rules/${encodeURIComponent(ruleId)}/pause`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function resumeWorkflowRule(
  ruleId: string,
  body: { idempotency_key: string },
): Promise<WorkflowRulePayload> {
  return request<WorkflowRulePayload>(
    `/api/workflows/rules/${encodeURIComponent(ruleId)}/resume`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function rollbackWorkflowRule(
  ruleId: string,
  body: { idempotency_key: string; target_version_number: number },
): Promise<WorkflowRulePayload> {
  return request<WorkflowRulePayload>(
    `/api/workflows/rules/${encodeURIComponent(ruleId)}/rollback`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function previewWorkflowRule(body: {
  spec: WorkflowRuleSpec;
  office_id?: string | null;
  sample_limit?: number;
}): Promise<WorkflowPreviewPayload> {
  return request<WorkflowPreviewPayload>('/api/workflows/preview', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function setGlobalAutomationPause(body: {
  idempotency_key: string;
  paused: boolean;
  reason?: string | null;
}): Promise<GlobalAutomationStatusPayload> {
  return request<GlobalAutomationStatusPayload>('/api/workflows/global-pause', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function listWorkflowRuns(params?: {
  rule_id?: string;
  limit?: number;
}): Promise<WorkflowRunPayload[]> {
  const query = new URLSearchParams();
  if (params?.rule_id) query.set('rule_id', params.rule_id);
  if (params?.limit !== undefined) query.set('limit', String(params.limit));
  const suffix = query.toString() ? `?${query.toString()}` : '';
  return request<WorkflowRunPayload[]>(`/api/workflows/runs${suffix}`);
}

export function listWorkflowApprovals(pendingOnly = false): Promise<WorkflowApprovalPayload[]> {
  const query = new URLSearchParams({ pending_only: String(pendingOnly) });
  return request<WorkflowApprovalPayload[]>(`/api/workflows/approvals?${query.toString()}`);
}

export function resolveWorkflowApproval(
  approvalId: string,
  body: { idempotency_key: string; approve: boolean; note?: string | null },
): Promise<WorkflowApprovalPayload> {
  return request<WorkflowApprovalPayload>(
    `/api/workflows/approvals/${encodeURIComponent(approvalId)}/resolve`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function listWorkflowAlerts(params?: {
  patient_id?: string;
  office_id?: string;
  active_only?: boolean;
}): Promise<WorkflowAlertPayload[]> {
  const query = new URLSearchParams();
  if (params?.patient_id) query.set('patient_id', params.patient_id);
  if (params?.office_id) query.set('office_id', params.office_id);
  if (params?.active_only !== undefined) query.set('active_only', String(params.active_only));
  const suffix = query.toString() ? `?${query.toString()}` : '';
  return request<WorkflowAlertPayload[]>(`/api/workflows/alerts${suffix}`);
}

export function acknowledgeWorkflowAlert(
  alertId: string,
  body: { idempotency_key: string; note?: string | null },
): Promise<WorkflowAlertPayload> {
  return request<WorkflowAlertPayload>(
    `/api/workflows/alerts/${encodeURIComponent(alertId)}/acknowledge`,
    { method: 'POST', body: JSON.stringify(body) },
  );
}

export function exportRulePack(body: {
  pack_name: string;
  rule_ids?: string[];
}): Promise<RulePackJson> {
  return request<RulePackJson>('/api/workflows/packs/export', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function previewRulePackImport(body: {
  pack: RulePackJson;
}): Promise<RulePackImportPreviewPayload> {
  return request<RulePackImportPreviewPayload>('/api/workflows/packs/preview-import', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function importRulePack(body: {
  idempotency_key: string;
  pack: RulePackJson;
}): Promise<RulePackImportResultPayload> {
  return request<RulePackImportResultPayload>('/api/workflows/packs/import', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function readOfficeBillingConfig(officeId: string): Promise<OfficeBillingConfigPayload> {
  return request<OfficeBillingConfigPayload>(
    `/api/offices/${encodeURIComponent(officeId)}/billing-config`,
  );
}

export function setOfficeBillingConfig(
  officeId: string,
  body: SetOfficeBillingConfigRequest,
): Promise<OfficeBillingConfigPayload> {
  return request<OfficeBillingConfigPayload>(
    `/api/offices/${encodeURIComponent(officeId)}/billing-config`,
    { method: 'PUT', body: JSON.stringify(body) },
  );
}

export function listPlanOfficeFeeSchedules(params?: {
  insurance_plan_id?: string;
  office_id?: string;
}): Promise<PlanOfficeFeeSchedulePayload[]> {
  const query = new URLSearchParams();
  if (params?.insurance_plan_id) query.set('insurance_plan_id', params.insurance_plan_id);
  if (params?.office_id) query.set('office_id', params.office_id);
  const suffix = query.toString() ? `?${query.toString()}` : '';
  return request<PlanOfficeFeeSchedulePayload[]>(`/api/plan-office-fee-schedules${suffix}`);
}

export function setPlanOfficeFeeSchedule(
  body: SetPlanOfficeFeeScheduleRequest,
): Promise<PlanOfficeFeeSchedulePayload> {
  return request<PlanOfficeFeeSchedulePayload>('/api/plan-office-fee-schedules', {
    method: 'PUT',
    body: JSON.stringify(body),
  });
}

export function readOutboundMessagingPause(): Promise<OutboundMessagingStatusPayload> {
  return request<OutboundMessagingStatusPayload>('/api/messaging/outbound-pause');
}

export function setOutboundMessagingPause(
  body: SetOutboundMessagingPauseRequest,
): Promise<OutboundMessagingStatusPayload> {
  return request<OutboundMessagingStatusPayload>('/api/messaging/outbound-pause', {
    method: 'PUT',
    body: JSON.stringify(body),
  });
}

export async function readDiagnosticsSnapshot(
  format: 'json' | 'markdown' = 'json',
): Promise<{ text: string; filename: string; mime: string }> {
  const response = await fetch(`/api/diagnostics/snapshot?format=${encodeURIComponent(format)}`, {
    credentials: 'same-origin',
  });
  if (!response.ok) throw await apiErrorFrom(response);
  const text = await response.text();
  return {
    text,
    filename: format === 'markdown' ? 'prakari-diagnostics.md' : 'prakari-diagnostics.json',
    mime: format === 'markdown' ? 'text/markdown;charset=utf-8' : 'application/json;charset=utf-8',
  };
}

export function readPatientReliability(
  patientId: string,
  officeId?: string,
): Promise<PatientReliabilityPayload> {
  const query = new URLSearchParams();
  if (officeId) query.set('office_id', officeId);
  const suffix = query.toString() ? `?${query.toString()}` : '';
  return request<PatientReliabilityPayload>(
    `/api/patients/${encodeURIComponent(patientId)}/reliability${suffix}`,
  );
}

export function readReliabilityPolicy(): Promise<ReliabilityPolicyPayload> {
  return request<ReliabilityPolicyPayload>('/api/practice/reliability-policy');
}

export function setReliabilityPolicy(
  body: SetReliabilityPolicyRequest,
): Promise<ReliabilityPolicyPayload> {
  return request<ReliabilityPolicyPayload>('/api/practice/reliability-policy', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function readAnalyticsGoals(): Promise<AnalyticsGoalsPayload> {
  return request<AnalyticsGoalsPayload>('/api/practice/analytics-goals');
}

export function setAnalyticsGoals(
  body: SetAnalyticsGoalsRequest,
): Promise<AnalyticsGoalsPayload> {
  return request<AnalyticsGoalsPayload>('/api/practice/analytics-goals', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function readMorningHuddle(
  officeId: string,
  date?: string,
): Promise<MorningHuddlePayload> {
  const query = new URLSearchParams({ office_id: officeId });
  if (date) query.set('date', date);
  return request<MorningHuddlePayload>(`/api/huddle?${query.toString()}`);
}

export type ScorecardQueryOptions = {
  period?: string;
  from?: string;
  to?: string;
  office_id?: string;
};

export function readPracticeScorecard(
  options: ScorecardQueryOptions = {},
): Promise<PracticeScorecardPayload> {
  const query = new URLSearchParams();
  if (options.period) query.set('period', options.period);
  if (options.from) query.set('from', options.from);
  if (options.to) query.set('to', options.to);
  if (options.office_id) query.set('office_id', options.office_id);
  const suffix = query.toString() ? `?${query.toString()}` : '';
  return request<PracticeScorecardPayload>(`/api/scorecard${suffix}`);
}
