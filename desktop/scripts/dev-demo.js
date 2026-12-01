const { spawn } = require('node:child_process');
const path = require('node:path');
const { hasUiBuild, startDemoServer } = require('./demo-server');

async function main() {
  if (!hasUiBuild()) {
    console.error('ui/dist is missing. Run: cd ui && npm run build');
    process.exit(1);
  }

  const server = await startDemoServer();
  const electronPath = require('electron');
  const app = spawn(electronPath, [path.resolve(__dirname, '..')], {
    stdio: 'inherit',
    env: { ...process.env, PRAKARI_SERVER_URL: server.url },
  });

  let stopping = false;
  const shutdown = async (code) => {
    if (stopping) {
      return;
    }
    stopping = true;
    app.kill();
    await server.stop();
    process.exit(code);
  };

  app.on('exit', (code) => shutdown(code ?? 0));
  process.on('SIGINT', () => shutdown(130));
  process.on('SIGTERM', () => shutdown(143));
}

main().catch((failure) => {
  console.error(failure.message);
  process.exit(1);
});
