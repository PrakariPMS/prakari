import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { ROLE_TEMPLATE_PERMISSIONS } from '../menu/roleTemplates.ts';
import { chartRoleProfile, railOrderFor } from './railOrder.ts';

describe('chartRoleProfile and railOrderFor', () => {
  it('prioritizes medical risk and plan for Dentist', () => {
    assert.equal(chartRoleProfile(ROLE_TEMPLATE_PERMISSIONS.dds), 'dentist');
    assert.deepEqual(railOrderFor(ROLE_TEMPLATE_PERMISSIONS.dds), ['history', 'plan', 'perio', 'glance', 'prescriptions']);
  });

  it('prioritizes medical risk and perio summary for Hygienist', () => {
    assert.equal(chartRoleProfile(ROLE_TEMPLATE_PERMISSIONS.hyg), 'hygienist');
    assert.deepEqual(railOrderFor(ROLE_TEMPLATE_PERMISSIONS.hyg), ['history', 'perio', 'plan', 'glance', 'prescriptions']);
  });

  it('prioritizes treatment plan and financial glance for Treatment Coordinator', () => {
    assert.equal(chartRoleProfile(ROLE_TEMPLATE_PERMISSIONS.tc), 'coordinator');
    assert.deepEqual(railOrderFor(ROLE_TEMPLATE_PERMISSIONS.tc), ['plan', 'glance', 'history', 'perio', 'prescriptions']);
  });

  it('prioritizes financial glance and plan for Front Desk and Owner', () => {
    assert.equal(chartRoleProfile(ROLE_TEMPLATE_PERMISSIONS.fd), 'front_desk');
    assert.equal(chartRoleProfile(ROLE_TEMPLATE_PERMISSIONS.own), 'front_desk');
    assert.deepEqual(railOrderFor(ROLE_TEMPLATE_PERMISSIONS.own), ['glance', 'plan', 'history', 'perio', 'prescriptions']);
  });
});
