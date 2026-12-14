#!/usr/bin/env node

const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const framework = __dirname;
const project = process.cwd();
const command = process.argv[2];

function cargo(args) {
  const result = spawnSync(
    process.platform === 'win32' ? 'cargo.exe' : 'cargo',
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
  console.log('Run npm run build to create the app and installer.');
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

function build() {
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
  ferron build               Build the app and Windows installer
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
