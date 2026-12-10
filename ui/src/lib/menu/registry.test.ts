import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { describe, it } from 'node:test';
import { chartHandlers, chartRegistry, chartRun, RECORD } from './chart.ts';
import type { ChartActions } from './chart.ts';
import { lint, menuScreen, openRoot, pressMenu, rows } from './model.ts';
import type { Handlers, MenuContext, MenuOverlay, Provider } from './model.ts';
import {
  handlersFor,
  registry,
  scheduleHotkeys,
  scheduleRegistry,
  scheduleRootTitle,
  scheduleRun,
} from './registry.ts';
import type { ScheduleActions } from './registry.ts';
import { REPORT_PERMISSIONS } from './reports.ts';
import { ROLE_TEMPLATE_PERMISSIONS } from './roleTemplates.ts';
import { shellRun } from './shell.ts';

const noop = () => {};
const people: Provider = () => [];
const noActions = new Proxy({}, { get: () => noop }) as Parameters<typeof shellRun>[0];
const scheduleActions = new Proxy({}, { get: () => noop }) as ScheduleActions;
const chartActions = new Proxy({}, { get: () => noop }) as ChartActions;

function mergedHandlers(): Handlers {
  const base = handlersFor({ ...shellRun(noActions), ...scheduleRun(scheduleActions) }, { people });
  const chart = chartHandlers(chartActions);
  return {
    run: {
      ...base.run,
      ...chartRun(chartActions),
    },
    when: { ...base.when, ...chart.when },
    checked: { ...base.checked, ...chart.checked },
    provider: { ...base.provider, ...chart.provider },
    disabled: { ...base.disabled, ...chart.disabled },
  };
}

function dayBookHandlers(): Handlers {
  return handlersFor({ ...shellRun(noActions), ...scheduleRun(scheduleActions) }, { people });
}

function parseRustPermissions(): {
  allPermissions: Set<string>;
  templates: Record<string, string[]>;
  operations: Set<string>;
} {
  const source = readFileSync(new URL('../../../../src/permissions.rs', import.meta.url), 'utf8');
  const variantToName = new Map<string, string>();
  for (const match of source.matchAll(/Permission::([A-Za-z0-9_]+)\s*=>\s*"([^"]+)"/g)) {
    variantToName.set(match[1], match[2]);
  }
  const constToKey = new Map<string, string>();
  for (const match of source.matchAll(/pub const ([A-Z0-9_]+): &str = "([^"]+)";/g)) {
    constToKey.set(match[1], match[2]);
  }
  const templatesStart = source.indexOf('pub const ROLE_TEMPLATES: &[RoleTemplate] = &[');
  const templatesEnd = source.indexOf('pub(crate) fn seed_role_templates', templatesStart);
  const templatesBlock = source.slice(templatesStart, templatesEnd);
  const templates: Record<string, string[]> = {};
  for (const match of templatesBlock.matchAll(/RoleTemplate\s*\{[\s\S]*?key:\s*("([^"]+)"|([A-Z0-9_]+)),[\s\S]*?permissions:\s*&\[([\s\S]*?)\],/g)) {
    const key = match[2] ?? constToKey.get(match[3] ?? '') ?? '';
    const permissions = [...match[4].matchAll(/Permission::([A-Za-z0-9_]+)/g)].map((entry) => {
      const name = variantToName.get(entry[1]);
      if (name === undefined) throw new Error(`unknown Permission variant ${entry[1]}`);
      return name;
    });
    templates[key] = permissions;
  }
  const operations = new Set<string>();
  const mapBlock = source.slice(
    source.indexOf('pub const PERMISSION_MAP:'),
    source.indexOf('pub const INTERNAL_READS:'),
  );
  for (const match of mapBlock.matchAll(/\(\s*"([a-z0-9_]+)"\s*,\s*Permission::/g)) {
    operations.add(match[1]);
  }
  for (const reportFile of ['production.rs', 'denials.rs', 'payer_variance.rs', 'unconfirmed.rs', 'close_history.rs', 'month_close.rs']) {
    const reportSource = readFileSync(new URL(`../../../../src/reports/${reportFile}`, import.meta.url), 'utf8');
    const nameMatch = reportSource.match(/const NAME: &str = "([^"]+)";/);
    if (nameMatch) operations.add(nameMatch[1]);
  }
  return { allPermissions: new Set(variantToName.values()), templates, operations };
}

describe('registry lint and structure', () => {
  it('lints the merged registry, schedule registry and chart registries with zero errors', () => {
    const handlers = mergedHandlers();
    const hotkeys = Object.values(scheduleHotkeys);
    assert.deepEqual(lint(registry, handlers, hotkeys), []);
    assert.deepEqual(lint(scheduleRegistry, dayBookHandlers(), hotkeys), []);
    assert.deepEqual(lint(chartRegistry, handlers, []), []);
  });
});

describe('every role template from src/permissions.rs matches declared row permissions', () => {
  const WITH_CURRENT: MenuContext['current'] = {
    patientId: 'p',
    chartId: 'c',
    name: 'A',
    chartNumber: '1',
    nextVisit: { appointmentId: 'a', officeId: 'o', date: '2026-01-01' },
  };

  it('keeps ROLE_TEMPLATE_PERMISSIONS and every declared registry permission aligned with src/permissions.rs', () => {
    const { allPermissions, templates } = parseRustPermissions();
    assert.deepEqual(ROLE_TEMPLATE_PERMISSIONS, templates);
    for (const [id, entry] of Object.entries(registry)) {
      const declared = [
        ...(entry.permission === undefined ? [] : [entry.permission]),
        ...(entry.alsoNeeds ?? []),
        ...(entry.needsAtOffice ?? []),
      ];
      for (const permission of declared) {
        assert.ok(allPermissions.has(permission), `${id} declares unknown permission ${permission}`);
      }
    }
    for (const permission of REPORT_PERMISSIONS) {
      assert.ok(allPermissions.has(permission), `REPORT_PERMISSIONS declares unknown permission ${permission}`);
    }
  });

  it('enables each root, patient, goto and dayend row for every role template iff its declared permissions are held', () => {
    const handlers = mergedHandlers();
    const { templates } = parseRustPermissions();
    for (const [role, permissions] of Object.entries(templates)) {
      for (const menuId of ['', 'patient', 'goto', 'dayend'] as const) {
        const ctx: MenuContext = {
          permissions,
          officePermissions: permissions,
          screen: 'schedule',
          current: WITH_CURRENT,
          emergencyTypes: 1,
        };
        const listed = rows(registry, menuId, ctx, handlers);
        for (const row of listed) {
          const entry = registry[row.id];
          const needed = [
            ...(entry.permission === undefined ? [] : [entry.permission]),
            ...(entry.alsoNeeds ?? []),
            ...(entry.needsAtOffice ?? []),
          ];
          const enabled = !row.dimmed && row.disabled !== true;
          if (row.id === 'reports') {
            assert.equal(enabled, REPORT_PERMISSIONS.some((p) => permissions.includes(p)), `${role} ${row.id}`);
          } else if (row.id === 'goto.worklists') {
            assert.equal(
              enabled,
              permissions.includes('claim.view') || permissions.includes('schedule.view'),
              `${role} ${row.id}`,
            );
          } else {
            assert.equal(enabled, needed.every((p) => permissions.includes(p)), `${role} ${row.id}`);
          }
        }
      }
    }
  });
});

describe('every registry row that reads or posts declares a permission', () => {
  const SERVER_OPERATION_BY_ROW: Readonly<Record<string, string>> = {
    find: 'search_people',
    'patient.chart': 'chart_header',
    'patient.book': 'book_appointment',
    'patient.book_plan': 'book_appointment',
    'patient.emergency': 'book_appointment',
    'patient.next': 'day_book',
    'patient.schedule': 'day_book',
    'patient.register': 'register_patient',
    'patient.insurance': 'add_coverage',
    'patient.verify_coverage': 'record_verification',
    'patient.predetermination': 'record_predetermination',
    'patient.predetermination_request': 'request_predetermination',
    'patient.details': 'registration_view',
    'patient.update': 'set_person_details',
    'patient.provider': 'set_provider_of_record',
    'patient.follow_up_owner': 'set_treatment_follow_up_owner',
    'patient.recall_plan': 'set_recall_plan',
    'patient.referral': 'set_patient_referral',
    'patient.outreach': 'set_outreach_stop',
    'patient.follow_up': 'record_recall_contact',
    'patient.ledger': 'patient_ledger',
    'patient.membership': 'patient_membership',
    'patient.claims': 'patient_claims',
    'patient.estimate': 'patient_estimate',
    'patient.communication': 'set_communication_preference',
    'patient.forms': 'file_signed_form',
    'patient.merge': 'merge_patients',
    'goto.schedule': 'day_book',
    'goto.recall': 'due_recall',
    'goto.waitlist': 'list_waitlist',
    'goto.tasks': 'list_tasks',
    'goto.exceptions': 'daily_exceptions',
    'goto.intake_requests': 'list_web_intake_requests',
    'goto.attention': 'day_book',
    'goto.unscheduled': 'cancelled_visits',
    'goto.reviews': 'pending_breakglass_reviews',
    'goto.record_bundle': 'pull_record_bundle',
    'goto.worklists': 'denials',
    'goto.import': 'import_remittance',
    'goto.chart': 'chart_header',
    'dayend.sheet': 'day_sheet',
    'dayend.huddle': 'morning_huddle',
    'dayend.scorecard': 'practice_scorecard',
    'dayend.deposit': 'post_deposit',
    'dayend.close': 'close_the_books',
    'dayend.reopen': 'reopen_period',
    'dayend.close_history': 'close_history',
    'dayend.month_close': 'month_close',
    reports: 'production',
    'appointment.confirm': 'confirm_appointment',
    'appointment.left_message': 'leave_message',
    'appointment.arrive': 'mark_arrived',
    'appointment.seat': 'seat_patient',
    'appointment.check_out': 'check_out',
    'appointment.reschedule': 'reschedule_appointment',
    'appointment.try_in': 'convert_lab_case_to_try_in',
    'appointment.lab_contact': 'record_lab_case_patient_contact',
    'appointment.provider_late': 'shift_provider_day',
    'appointment.book_next_recall': 'book_appointment',
    'appointment.good_faith_estimate': 'good_faith_estimate',
    'appointment.scan_card': 'scan_insurance_card',
    'appointment.deposit': 'collect_appointment_deposit',
    'appointment.no_show': 'mark_no_show',
    'appointment.cancel': 'cancel_appointment',
    'recall.book': 'book_appointment',
    'recall.outcome': 'record_recall_contact',
    'ledger.charge': 'post_charges',
    'ledger.payment': 'take_payment',
    'ledger.payment_plan': 'set_up_payment_plan',
    'ledger.end_payment_plan': 'end_payment_plan',
    'ledger.refund': 'refund_receipt',
    'ledger.unapply': 'unapply_allocation',
    'ledger.apply_credit': 'apply_credit',
    'ledger.waive_fee': 'waive_late_cancel_fee',
    'ledger.reverse': 'reverse_entry',
    'gfe.give': 'give_good_faith_estimate',
    'claims.new': 'create_claim',
    'claims.attach': 'attach_claim_documents',
    'claims.submit': 'submit_claim_paper',
    'claims.eob': 'post_eob',
    'claims.recoup': 'post_recoupment',
    'claims.unpost': 'unpost_carrier_payment',
    'claims.close': 'close_claim',
    'claims.refuse': 'reject_claim',
    'claims.discard': 'discard_claim',
    'claims.amend': 'replace_claim',
    'claims.fix': 'revise_procedure',
    'estimate.correct_max': 'correct_annual_max_accumulator',
    'reviews.review': 'review_breakglass',
    'reviews.flag': 'review_breakglass',
    'reviews.undo': 'undo_breakglass_review',
    'setup.close_day': 'close_office_day',
    'setup.users': 'list_users',
    'setup.sessions': 'list_active_sessions',
    'setup.fees': 'set_fee',
    'setup.dhmo_plan': 'create_dhmo_plan',
    'setup.provider_network': 'set_provider_plan_network',
    'setup.idle_lock': 'set_idle_lock_minutes',
    'setup.referral_sources': 'set_referral_source',
    'setup.labs': 'set_lab',
    'setup.referral_providers': 'set_referral_provider',
    'setup.policies': 'set_practice_policies',
    'setup.export': 'practice_export',
    'setup.online_booking': 'set_online_booking_rule',
    'setup.api_clients': 'list_api_clients',
    'setup.integrations': 'list_integrations',
    'setup.workflows': 'list_workflow_rules',
    'setup.exception_thresholds': 'set_exception_thresholds',
    'setup.office_billing': 'set_office_billing_config',
    'setup.analytics_goals': 'set_analytics_goals',
    'view.staging_evidence': 'staging_evidence',
    'view.srp_recommendations': 'current_perio_exam',
    'view.compare': 'compare_perio_exam',
    'view.compare_graph': 'compare_perio_exam',
    'view.export_perio': 'export_perio_exam',
    'view.print_exam': 'current_perio_exam',
    'view.exam_versions': 'perio_exam_versions',
    'view.tooth': 'chart_documents',
    'tasks.open': 'list_tasks',
    'tasks.new': 'create_staff_task',
    'tasks.complete': 'complete_staff_task',
    'tasks.reassign': 'assign_staff_task',
    'tasks.snooze': 'snooze_staff_task',
    'tasks.reopen': 'reopen_staff_task',
    'tasks.cancel': 'cancel_staff_task',
  };

  const CLIENT_OR_SCOPED_ROWS: Readonly<Record<string, string>> = {
    'patient.clear': 'client',
    'opening.30': 'schedule_view',
    'opening.60': 'schedule_view',
    'opening.90': 'schedule_view',
    'opening.clear': 'schedule_view',
    'goto.today': 'schedule_view',
    'goto.next': 'schedule_view',
    'goto.previous': 'schedule_view',
    'goto.attention_clear': 'schedule_view',
    'goto.office': 'schedule_view',
    'goto.open_day': 'schedule_view',
    'goto.next_visit': 'schedule_view',
    'goto.previous_visit': 'schedule_view',
    'view.operatory': 'schedule_view',
    'view.provider': 'schedule_view',
    'view.week': 'schedule_view',
    'view.density': 'schedule_view',
    'view.privacy': 'schedule_or_home_patient',
    'dayend.print': 'card_open',
    'dayend.day': 'card_open',
    'report.period': 'card_open',
    'report.filter': 'card_open',
    'report.drill': 'card_open',
    'report.back': 'card_open',
    'report.open': 'card_open',
    'report.print': 'card_open',
    'report.export': 'card_open',
    'estimate.print': 'card_open',
    'gfe.print': 'card_open',
    'ledger.statement': 'card_open',
    'ledger.family_statement': 'card_open',
    help: 'client',
    'recall.due': 'card_open',
    'recall.unbooked': 'card_open',
    'recall.back': 'card_open',
    undo: 'undo',
    signout: 'auth',
    'setup.second_factor': 'auth',
    'setup.quick_buttons': 'client',
    'setup.learn': 'client',
    'view.primary': 'chart_open',
    'view.exam': 'chart_open',
    'view.entry_date': 'chart_open',
    'view.skip_implants': 'chart_open',
    'view.alternate_recession': 'chart_open',
    'record.unsaved.send': 'chart_open',
    'record.unsaved.discard': 'chart_open',
    'record.unsaved.sign_in': 'chart_open',
  };

  it('classifies every leaf row of the merged registry and requires a permission gate on every server flow', () => {
    const { operations } = parseRustPermissions();
    const recordLeaves = Object.entries(registry)
      .filter(([id, entry]) => id.startsWith(`${RECORD}.`) && entry.run !== undefined && !(id in CLIENT_OR_SCOPED_ROWS))
      .map(([id]) => id);
    const allLeaves = Object.entries(registry)
      .filter(([, entry]) => entry.run !== undefined || entry.provider !== undefined)
      .map(([id]) => id)
      .sort();
    const classified = [
      ...Object.keys(SERVER_OPERATION_BY_ROW),
      ...Object.keys(CLIENT_OR_SCOPED_ROWS),
      ...recordLeaves,
    ].sort();
    assert.deepEqual(classified, allLeaves);
    for (const id of Object.keys(SERVER_OPERATION_BY_ROW)) {
      assert.equal(id in CLIENT_OR_SCOPED_ROWS, false, `${id} listed twice`);
      const operation = SERVER_OPERATION_BY_ROW[id];
      assert.ok(operations.has(operation), `${id} references unknown server operation ${operation}`);
      const entry = registry[id];
      const hasDirect =
        entry.permission !== undefined ||
        (entry.alsoNeeds?.length ?? 0) > 0 ||
        (entry.needsAtOffice?.length ?? 0) > 0;
      const hasAlternativeGuard =
        (id === 'reports' && entry.disabled === 'reports:none') ||
        (id === 'goto.worklists' && entry.disabled === 'worklists:none') ||
        (id === 'claims.refuse' && entry.alsoDisabled === 'claim:refuse:unpermitted');
      assert.ok(hasDirect || hasAlternativeGuard, `${id} calls ${operation} without declaring a permission`);
    }
    for (const id of recordLeaves) {
      const entry = registry[id];
      const hasDirect =
        entry.permission !== undefined ||
        (entry.alsoNeeds?.length ?? 0) > 0 ||
        (entry.needsAtOffice?.length ?? 0) > 0;
      assert.ok(hasDirect, `${id} under record lacks a permission`);
    }
  });
});

describe('claims refusal and patient menu arrival', () => {
  const refuseRow = (permissions: string[], officePermissions: string[], claimActions: string[]) =>
    rows(registry, 'claims', { permissions, officePermissions, screen: 'schedule', claimsOpen: true, claimActions }, dayBookHandlers()).find(
      (row) => row.id === 'claims.refuse',
    );

  it('gates claims.refuse by claim.prepare for reject and office claim.adjudicate for deny', () => {
    assert.equal(refuseRow(['claim.prepare'], [], ['reject'])?.disabled, undefined);
    assert.equal(refuseRow(['claim.adjudicate'], ['claim.adjudicate'], ['deny'])?.disabled, undefined);
    assert.equal(refuseRow(['claim.adjudicate'], [], ['deny'])?.disabled, true);
    assert.equal(refuseRow(['claim.prepare', 'claim.adjudicate'], ['claim.adjudicate'], ['submit'])?.disabled, true);
  });

  it('places patient.clear last and highlights the first enabled row on opening patient menu', () => {
    const handlers = mergedHandlers();
    const current: MenuContext['current'] = {
      patientId: 'p',
      chartId: 'c',
      name: 'Owen Mbeki',
      chartNumber: '1004',
      nextVisit: { appointmentId: 'a', officeId: 'o', date: '2026-11-22' },
    };
    const ctx: MenuContext = {
      permissions: ROLE_TEMPLATE_PERMISSIONS.fd,
      officePermissions: ROLE_TEMPLATE_PERMISSIONS.fd,
      screen: 'schedule',
      current,
      emergencyTypes: 1,
    };
    const listed = rows(registry, 'patient', ctx, handlers);
    assert.equal(listed[listed.length - 1]?.id, 'patient.clear');
    const opened = pressMenu(openRoot(), 'p', registry, ctx, handlers);
    if (opened === null || opened.overlay.type !== 'menu') throw new Error('expected patient menu');
    const screen = menuScreen(registry, opened.overlay as MenuOverlay, ctx, handlers, scheduleRootTitle);
    const firstEnabled = screen.rows.find((row) => !row.dimmed && row.disabled !== true);
    const highlighted = screen.rows.find((row) => row.highlighted);
    assert.equal(highlighted?.id, firstEnabled?.id);
  });
});
