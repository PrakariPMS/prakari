import { after, it } from 'node:test';

import { Browser, guard } from './browser.ts';
import { walkRolesForShard } from './role-walk.ts';

const page = new Browser('prakari-role-walk-1', process.env.PRAKARI_DEMO_URL ?? '');

after(async () => {
  await page.close();
});

it('walks demo roles for shard 1 of 3', async (t) => {
  await walkRolesForShard(page, 1, 3, async (roleName, run) => {
    await t.test(roleName, () => guard(page, `role walk ${roleName}`, run));
  });
});
