// Proves the agent's restart and rollback rules on the real service manager of a
// DISPOSABLE CI runner: it installs and reconfigures services as administrator.
// It refuses to run unless CI=true.
//
//   node scripts/ci/agent-service.mjs build   controld, the agent and a crashing update
//   node scripts/ci/agent-service.mjs test    (administrator on Windows, root on Linux)
import { execFileSync, spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

if (process.env.CI !== 'true') {
  console.error('refusing to run: this installs real services; it is meant for disposable CI runners (CI=true)');
  process.exit(2);
}

const windows = process.platform === 'win32';
const repo = process.cwd();
const work = path.join(process.env.RUNNER_TEMP || os.tmpdir(), 'agent-ci');
const exe = (name) => (windows ? `${name}.exe` : name);
const OLD = '0.9.0';
const CRASH = '0.9.1';
const controld = path.join(work, 'bin', exe('controld'));
const oldAgent = path.join(work, 'bin', 'old', exe('agent-bin'));
const crashAgent = path.join(work, 'bin', 'crash', exe('agent-bin'));
// Where the test writes. On Linux it runs as root after an unprivileged build, so
// it keeps its files out of the runner's directories (set by test()).
let stateDir;
let serveDir;
let dataDir;
let controldLog;
const token = randomBytes(32).toString('hex');
const api = 'http://127.0.0.1:8080';
const installed = [];

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

// Nothing secret reaches the job log.
const redact = (text) =>
  String(text)
    .split(token).join('[token]')
    .replace(/-----BEGIN[\s\S]*?-----END[^-]*-----/g, '[pem]');

function run(file, args, options = {}) {
  try {
    return execFileSync(file, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], maxBuffer: 1 << 26, ...options });
  } catch (error) {
    throw new Error(redact(`${file} ${args.join(' ')} failed (${error.status}):\n${error.stdout || ''}\n${error.stderr || ''}`));
  }
}

function assert(condition, message) {
  if (!condition) throw new Error(`assertion failed: ${message}`);
}

async function waitFor(what, seconds, probe, interval = 1000) {
  const deadline = Date.now() + seconds * 1000;
  let last;
  while (Date.now() < deadline) {
    try {
      const value = await probe();
      if (value) return value;
    } catch (error) {
      last = error;
    }
    await sleep(interval);
  }
  throw new Error(`timed out after ${seconds}s waiting for ${what}${last ? `: ${redact(last.message)}` : ''}`);
}

// ---------------------------------------------------------------- build

function build() {
  fs.mkdirSync(path.dirname(oldAgent), { recursive: true });
  fs.mkdirSync(path.dirname(crashAgent), { recursive: true });
  const target = path.join(work, 'target');
  const inherit = { stdio: 'inherit' };
  execFileSync('go', ['build', '-o', controld, './cmd/controld'], { cwd: path.join(repo, 'control-plane'), ...inherit });
  const cargo = (manifest, version) =>
    execFileSync('cargo', ['build', '-p', 'agent-bin', '--manifest-path', manifest], {
      env: { ...process.env, CARGO_TARGET_DIR: target, SQLAUDIT_VERSION: version },
      ...inherit,
    });
  const built = path.join(target, 'debug', exe('agent-bin'));
  cargo(path.join(repo, 'agent', 'Cargo.toml'), OLD);
  fs.copyFileSync(built, oldAgent);

  // The update that crashes at start: a copy of the sources, patched to abort
  // right after the startup rollback check. --version still works.
  const src = path.join(work, 'crash-src');
  const skip = (from) => !['target', 'node_modules'].includes(path.basename(from));
  for (const dir of ['agent', 'proto']) {
    fs.cpSync(path.join(repo, dir), path.join(src, dir), { recursive: true, filter: skip });
  }
  const runner = path.join(src, 'agent', 'crates', 'agent-bin', 'src', 'runner.rs');
  const text = fs.readFileSync(runner, 'utf8').replace(/\r\n/g, '\n');
  const anchor = '    let (trigger_tx, mut trigger_rx) = mpsc::unbounded_channel();\n';
  assert(text.split(anchor).length === 2, 'the crash patch anchor is not exactly once in runner.rs');
  fs.writeFileSync(runner, text.replace(anchor, `    if std::hint::black_box(true) {\n        std::process::abort();\n    }\n${anchor}`));
  cargo(path.join(src, 'agent', 'Cargo.toml'), CRASH);
  fs.copyFileSync(built, crashAgent);
  for (const [binary, version] of [[oldAgent, OLD], [crashAgent, CRASH]]) {
    assert(run(binary, ['--version']).trim() === version, `${binary} is not version ${version}`);
  }
}

// ---------------------------------------------------------------- control plane

async function request(method, url, body) {
  const response = await fetch(api + url, {
    method,
    headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' },
    body: body && JSON.stringify(body),
    signal: AbortSignal.timeout(20000),
  });
  const bytes = Buffer.from(await response.arrayBuffer());
  let json;
  try {
    json = JSON.parse(bytes.toString('utf8'));
  } catch {
    json = undefined;
  }
  return { status: response.status, json, bytes };
}

const controldEnv = () => ({ ...process.env, CONTROLD_ADMIN_TOKEN: token });

async function startControld() {
  fs.mkdirSync(serveDir, { recursive: true });
  fs.mkdirSync(dataDir, { recursive: true });
  fs.copyFileSync(oldAgent, path.join(serveDir, exe('agent-bin')));
  const log = fs.openSync(controldLog, 'w');
  const child = spawn(
    controld,
    ['--data-dir', dataDir, '--db-path', path.join(dataDir, 'controld.db'), '--grpc-addr', '127.0.0.1:9443',
      '--http-addr', '127.0.0.1:8080', '--agent-binary-dir', serveDir, '--advertise-addr', 'https://localhost:9443'],
    { env: controldEnv(), stdio: ['ignore', log, log] },
  );
  try {
    await waitFor('controld', 60, async () => (await request('GET', '/api/agents')).status === 200);
  } catch (error) {
    // A controld left running would keep this process, and the job, alive.
    child.kill();
    console.error(redact(fs.readFileSync(controldLog, 'utf8')));
    throw error;
  }
  return child;
}

async function createInstance(id) {
  const created = await request('POST', '/api/instances', {
    id, name: id, host: '127.0.0.1', port: 1433, environment: 'ci', sql_auth: 'windows', categories: [],
  });
  assert(created.status === 201, `create instance ${id}: ${created.status}`);
}

// The agent's configuration with the mock source and the default certificate names.
function writeConf(dir, id) {
  const lines = [
    `INSTANCE_ID=${id}`,
    'CONTROLD_ADDR=https://localhost:9443',
    'TLS_CERT=client.crt',
    'TLS_KEY=client.key',
    'TLS_CA=ca.crt',
    'BUFFER_PATH=audit-buffer.dat',
    'SOURCE=mock',
  ];
  fs.writeFileSync(path.join(dir, 'agent.conf'), `${lines.join('\n')}\n`, { mode: 0o600 });
}

// ---------------------------------------------------------------- service manager

const sc = (...args) => run('sc.exe', args);
const systemctl = (...args) => run('systemctl', args);

function service(id) {
  const name = windows ? `SqlAuditAgent$${id}` : `sqlaudit-agent-${id}.service`;
  const dir = windows
    ? path.join(process.env.ProgramFiles, 'SQL Audit Platform', 'agent', id)
    : path.join('/opt/sql-audit-platform/agent', id);
  const state = () => (windows ? /STATE\s*:\s*\d+\s+(\w+)/.exec(sc('query', name))?.[1] : systemctl('show', '-p', 'ActiveState', '--value', name).trim());
  return {
    id,
    name,
    dir,
    pid: () => Number(windows ? /PID\s*:\s*(\d+)/.exec(sc('queryex', name))?.[1] : systemctl('show', '-p', 'MainPID', '--value', name).trim()),
    async stop() {
      if (!windows) return void systemctl('stop', name);
      if (state() !== 'STOPPED') sc('stop', name);
      await waitFor(`${name} to stop`, 60, () => state() === 'STOPPED');
    },
    async start() {
      if (windows) sc('start', name);
      else systemctl('start', name);
      await waitFor(`${name} to run`, 60, () => state() === (windows ? 'RUNNING' : 'active'));
    },
    log(lines = 400) {
      try {
        if (!windows) return run('journalctl', ['-u', name, '--no-pager', '-o', 'cat', '-n', String(lines)]);
        return fs.readFileSync(path.join(dir, 'logs', 'agent.log'), 'utf8').split('\n').slice(-lines).join('\n');
      } catch (error) {
        return `(no log: ${error.message})`;
      }
    },
    status() {
      try {
        if (!windows) return run('systemctl', ['show', name, '-p', 'ActiveState', '-p', 'SubState', '-p', 'MainPID', '-p', 'Restart', '-p', 'NRestarts']);
        return sc('queryex', name) + sc('qfailure', name) + sc('qfailureflag', name);
      } catch (error) {
        return `(no status: ${error.message})`;
      }
    },
  };
}

async function installAgent(id) {
  await createInstance(id);
  const conf = path.join(stateDir, 'conf', id);
  fs.mkdirSync(conf, { recursive: true });
  run(controld, ['issue-agent', '--instance-id', id, '--out', conf, '--data-dir', dataDir, '--db-path', path.join(dataDir, 'controld.db')], { env: controldEnv() });
  writeConf(conf, id);
  const svc = service(id);
  installed.push(svc);
  console.log(redact(run(oldAgent, ['install', '--config', path.join(conf, 'agent.conf')], { timeout: 180000 })));
  return svc;
}

// ---------------------------------------------------------------- observations

async function orders(id) {
  const response = await request('GET', `/api/agents/${id}/orders`);
  assert(response.status === 200, `orders of ${id}: ${response.status}`);
  return response.json;
}

async function agent(id) {
  return (await request('GET', '/api/agents')).json.find((a) => a.id === id);
}

const restartAvailable = (id) =>
  waitFor(`${id} to advertise restart`, 150, async () => {
    const state = await orders(id);
    return state.actions.restart.available && state;
  });

// An order goes requested, received, done, and a new process replaces the old one.
async function restartWorks(svc) {
  const before = await restartAvailable(svc.id);
  const pid = svc.pid();
  assert(pid > 0, 'no service process');
  const created = await request('POST', `/api/agents/${svc.id}/orders`, { action: 'restart' });
  assert(created.status === 202 && created.json.state === 'requested', `create order: ${created.status} ${JSON.stringify(created.json)}`);
  const seen = new Set([created.json.state]);
  const done = await waitFor(
    'the restart to be done',
    180,
    async () => {
      const order = (await orders(svc.id)).orders[0];
      seen.add(order.state);
      return order.state === 'done' && order;
    },
    250,
  );
  assert(seen.has('received') && done.received_at && done.completed_at && done.agent_started_at, `states seen: ${[...seen]}`);
  const after = await orders(svc.id);
  assert(after.started_at !== before.started_at, 'the agent start time did not change');
  const next = svc.pid();
  assert(next > 0 && next !== pid, `the service process did not change (${pid} -> ${next})`);
  return next;
}

// Restart is refused with the reason and the agent keeps running.
async function restartRefused(svc) {
  const state = await waitFor(`${svc.id} to report the recovery as not configured`, 150, async () => {
    const current = await orders(svc.id);
    const restart = current.actions.restart;
    return restart.code === 'restart_not_supported' && restart.message.includes('recovery settings') && current;
  });
  assert(!state.actions.restart.available && state.manual_commands.length > 0, 'no manual command');
  const pid = svc.pid();
  const refused = await request('POST', `/api/agents/${svc.id}/orders`, { action: 'restart' });
  assert(refused.status === 409 && refused.json.code === 'restart_not_supported', `expected 409: ${refused.status}`);
  const seen = (await agent(svc.id)).last_seen_at;
  await waitFor('another heartbeat', 90, async () => (await agent(svc.id)).last_seen_at !== seen);
  assert(svc.pid() === pid && pid > 0, 'the agent did not keep running');
}

// ---------------------------------------------------------------- scenarios

async function installedByAgentBin() {
  const svc = await installAgent('ci-a');
  const pid = await restartWorks(svc);
  const again = await request('POST', `/api/agents/${svc.id}/orders`, { action: 'restart' });
  assert(again.status === 429, `a second restart right away: ${again.status}`);
  // Two more heartbeats: the handled order is not run again.
  await sleep(75000);
  assert(svc.pid() === pid, 'the order ran twice');
  assert((await orders(svc.id)).orders.length === 1, 'unexpected orders');
  await svc.stop();
}

const restartTriple = 'restart/5000/restart/5000/restart/5000';

async function windowsOldScriptSettings() {
  const svc = await installAgent('ci-b1');
  await restartAvailable(svc.id);
  await svc.stop();
  sc('failure', svc.name, 'reset=', '86400', 'actions=', restartTriple);
  sc('failureflag', svc.name, '0');
  assert(/:\s*FALSE/.test(sc('qfailureflag', svc.name)), 'the flag was not cleared');
  await svc.start();
  await waitFor('the flag to be repaired', 60, () => /:\s*TRUE/.test(sc('qfailureflag', svc.name)));
  await restartWorks(svc);
  await svc.stop();
}

async function windowsRebootActions() {
  const svc = await installAgent('ci-b2');
  await restartAvailable(svc.id);
  await svc.stop();
  sc('failureflag', svc.name, '0');
  sc('failure', svc.name, 'reset=', '86400', 'actions=', 'reboot/600000/reboot/600000/reboot/600000');
  await svc.start();
  await restartRefused(svc);
  const actions = sc('qfailure', svc.name);
  assert(actions.includes('REBOOT') && !actions.includes('RESTART'), `the reboot actions changed:\n${actions}`);
  assert(/:\s*FALSE/.test(sc('qfailureflag', svc.name)), 'the flag was armed on reboot actions');
  await svc.stop();
  sc('failure', svc.name, 'reset=', '0', 'actions=', '');
}

async function windowsDisabled() {
  const svc = await installAgent('ci-b3');
  await restartAvailable(svc.id);
  sc('config', svc.name, 'start=', 'disabled');
  await restartRefused(svc);
  await svc.stop();
}

async function linuxUnitSettings() {
  const svc = await installAgent('ci-c1');
  await restartAvailable(svc.id);
  const dropIns = `/etc/systemd/system/${svc.name}.d`;
  const dropIn = path.join(dropIns, 'ci.conf');
  fs.mkdirSync(dropIns, { recursive: true });
  fs.writeFileSync(dropIn, '[Service]\nRestart=no\n');
  systemctl('daemon-reload');
  systemctl('restart', svc.name);
  await restartRefused(svc);
  fs.unlinkSync(dropIn);
  systemctl('daemon-reload');
  await restartAvailable(svc.id);
  fs.writeFileSync(dropIn, '[Service]\nSuccessExitStatus=1\n');
  systemctl('daemon-reload');
  await restartRefused(svc);
  await svc.stop();
}

// The unit of the manual bundle's install-systemd.sh (no `service` subcommand).
async function linuxFactoryUnit() {
  const id = 'ci-c2';
  await createInstance(id);
  const bundle = await request('GET', `/api/instances/${id}/agent-bundle?os=linux`);
  assert(bundle.status === 200, `bundle: ${bundle.status}`);
  const dir = path.join(stateDir, 'bundle');
  fs.mkdirSync(dir, { recursive: true });
  const zip = path.join(stateDir, 'bundle.zip');
  fs.writeFileSync(zip, bundle.bytes, { mode: 0o600 });
  run('unzip', ['-o', '-q', zip, '-d', dir]);
  const script = fs.readdirSync(dir, { recursive: true }).find((f) => path.basename(String(f)) === 'install-systemd.sh');
  assert(script, 'the bundle has no install-systemd.sh');
  const bundleDir = path.dirname(path.join(dir, String(script)));
  writeConf(bundleDir, id);
  const svc = service(id);
  installed.push(svc);
  console.log(redact(run('sh', [path.join(bundleDir, 'install-systemd.sh')], { timeout: 180000 })));
  await restartWorks(svc);
  await svc.stop();
}

async function crashingUpdateRollsBack() {
  const svc = await installAgent('ci-d');
  await restartAvailable(svc.id);
  const pid = svc.pid();
  const served = path.join(serveDir, exe('agent-bin'));
  fs.copyFileSync(crashAgent, `${served}.new`);
  fs.renameSync(`${served}.new`, served);
  try {
    await waitFor('the update to be accepted', 90, async () => {
      const response = await request('POST', `/api/agents/${svc.id}/update`);
      return response.status === 202 && response.json.target_version === CRASH;
    });
    const rejected = () =>
      fs.readdirSync(svc.dir, { recursive: true })
        .map(String)
        .filter((f) => path.basename(f) === 'rejected.json')
        .some((f) => fs.readFileSync(path.join(svc.dir, f), 'utf8').includes(CRASH));
    await waitFor(`${CRASH} to be rolled back`, 420, rejected);
    const since = (await agent(svc.id)).last_seen_at;
    await waitFor('the old version to report again', 240, async () => {
      const current = await agent(svc.id);
      return current.online && current.version === OLD && current.last_seen_at !== since;
    });
    assert(run(path.join(svc.dir, exe('agent-bin')), ['--version']).trim() === OLD, 'the old binary is not back');
    assert(svc.pid() > 0 && svc.pid() !== pid, 'the service process did not change');
    const log = svc.log(100000);
    assert(
      log.includes('previous agent version restored; the restart guard verified'),
      'the verified startup rollback was not logged',
    );
    assert(
      !log.includes('nothing is verified to start the agent again'),
      'the startup rollback logged a blocked restart guard',
    );
  } finally {
    fs.copyFileSync(oldAgent, served);
  }
  await svc.stop();
}

async function test() {
  for (const binary of [controld, oldAgent, crashAgent]) {
    assert(fs.existsSync(binary), `${binary} is missing: run "build" first with the same RUNNER_TEMP`);
  }
  stateDir = windows ? work : fs.mkdtempSync(path.join(os.tmpdir(), 'agent-ci-state-'));
  serveDir = path.join(stateDir, 'serve');
  dataDir = path.join(stateDir, 'data');
  controldLog = path.join(stateDir, 'controld.log');
  const server = await startControld();
  const scenarios = windows
    ? [installedByAgentBin, windowsOldScriptSettings, windowsRebootActions, windowsDisabled, crashingUpdateRollsBack]
    : [installedByAgentBin, linuxUnitSettings, linuxFactoryUnit, crashingUpdateRollsBack];
  let current = '';
  try {
    for (const scenario of scenarios) {
      current = scenario.name;
      console.log(`::group::${current}`);
      await scenario();
      console.log('::endgroup::');
      console.log(`PASS ${current}`);
    }
  } catch (error) {
    console.log('::endgroup::');
    console.error(`FAIL ${current}: ${redact(error.stack || error)}`);
    for (const svc of installed) {
      console.log(`::group::${svc.name}\n${redact(svc.status())}\n${redact(svc.log())}\n::endgroup::`);
    }
    const log = fs.readFileSync(controldLog, 'utf8').split('\n').slice(-300).join('\n');
    console.log(`::group::controld\n${redact(log)}\n::endgroup::`);
    process.exitCode = 1;
  } finally {
    for (const svc of installed) {
      try {
        await svc.stop();
      } catch {
        // The runner is discarded; a service that will not stop changes nothing.
      }
    }
    server.kill();
  }
}

const command = process.argv[2];
if (command === 'build') build();
else if (command === 'test') await test();
else {
  console.error('usage: agent-service.mjs build|test');
  process.exit(2);
}
