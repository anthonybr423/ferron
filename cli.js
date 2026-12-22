#!/usr/bin/env node

const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const framework = __dirname;
const project = process.cwd();
const command = process.argv[2];

function cargo(args) {
  const result = spawnSync(
    'cargo',
    args,
    { cwd: project, stdio: 'inherit' },
  );

  if (result.error) {
    if (result.error.code === 'ENOENT') {
      console.error('Rust and Cargo are required. Install them from https://rustup.rs');
    } else {
      console.error(result.error.message);
    }
    return 1;
  }
  return result.status ?? 1;
}

function copyTemplateFile(file) {
  const destination = path.join(project, file);
  if (!fs.existsSync(destination)) {
    fs.copyFileSync(path.join(framework, 'template', file), destination);
    console.log(`Created ${file}`);
  }
}

function init() {
  const runtime = path.join(framework, 'config');
  const destination = path.join(project, 'config');
  if (fs.existsSync(destination)) {
    throw new Error('A config directory already exists. Refusing to overwrite it.');
  }

  fs.cpSync(runtime, destination, {
    recursive: true,
    filter: (source) => !path.relative(runtime, source).startsWith(`target${path.sep}`),
  });
  copyTemplateFile('main.rs');
  copyTemplateFile('index.html');
  if (!process.argv.includes('--no-config')) copyTemplateFile('config.toml');

  const packagePath = path.join(project, 'package.json');
  if (fs.existsSync(packagePath)) {
    const packageJson = JSON.parse(fs.readFileSync(packagePath, 'utf8'));
    packageJson.scripts = {
      ...packageJson.scripts,
      dev: 'ferron dev',
      build: 'ferron build',
      test: 'ferron test',
    };
    fs.writeFileSync(packagePath, `${JSON.stringify(packageJson, null, 2)}\n`);
  }

  console.log('\nFerron project created.');
  console.log('Run npm run dev to start the application.');
  console.log('Run npm run build to create the app and installer/package.');
  return 0;
}

function dev() {
  return cargo([
    'run',
    '--manifest-path',
    'config/Cargo.toml',
    '--bin',
    'ferron',
  ]);
}

const TARGETS = { win32: 'windows', linux: 'linux', darwin: 'macos' };
const TARGET_ALIASES = { windows: 'windows', win32: 'windows', linux: 'linux', macos: 'macos', darwin: 'macos' };

function targetOption() {
  const index = process.argv.findIndex((arg) => arg === '--target' || arg.startsWith('--target='));
  if (index === -1) return undefined;
  const arg = process.argv[index];
  const value = arg.includes('=') ? arg.split('=')[1] : process.argv[index + 1];
  const target = TARGET_ALIASES[value];
  if (!target) {
    throw new Error(`Unknown --target '${value ?? ''}'. Use windows, linux or macos.`);
  }
  return target;
}

function hasTool(tool, args = ['--version']) {
  const result = spawnSync(tool, args, { stdio: 'ignore' });
  return !result.error;
}

function build() {
  const host = TARGETS[process.platform];
  if (!host) {
    throw new Error(`Unsupported platform: ${process.platform}`);
  }
  const target = targetOption() ?? host;
  if (target !== host) {
    throw new Error(
      `Cannot build the ${target} package on ${host}. Native packaging must run on a ${target} machine.`,
    );
  }
  if (target === 'linux' && !hasTool('dpkg-deb')) {
    throw new Error('dpkg-deb was not found. Install it (sudo apt install dpkg) to build the .deb package.');
  }

  const status = cargo([
    'build',
    '--release',
    '--manifest-path',
    'config/Cargo.toml',
  ]);
  if (status !== 0) return status;
  return cargo([
    'run',
    '--release',
    '--manifest-path',
    'config/Cargo.toml',
    '--bin',
    'ferron-package',
    '--',
    '--target',
    target,
  ]);
}

function test() {
  return cargo(['test', '--manifest-path', 'config/Cargo.toml']);
}

function help() {
  console.log(`Ferron ${require('./package.json').version}

Usage:
  ferron init [--no-config]  Create a starter project
  ferron dev                 Start the application
  ferron build [--target t]  Package the app for this OS (windows: NSIS installer,
                             linux: .deb, macos: .app); t = windows|linux|macos
  ferron test                Run Rust tests

Requirements:
  Node.js 18 or newer
  Rust and Cargo from https://rustup.rs`);
  return 0;
}

try {
  switch (command) {
    case 'init':
      process.exitCode = init();
      break;
    case 'dev':
    case 'start':
      process.exitCode = dev();
      break;
    case 'build':
      process.exitCode = build();
      break;
    case 'test':
      process.exitCode = test();
      break;
    case '--version':
    case '-v':
      console.log(require('./package.json').version);
      break;
    case undefined:
    case '--help':
    case '-h':
      process.exitCode = help();
      break;
    default:
      console.error(`Unknown command: ${command}`);
      help();
      process.exitCode = 1;
  }
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
