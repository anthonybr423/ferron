#!/usr/bin/env node

const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const framework = __dirname;
const project = process.cwd();
const command = process.argv[2];

function cargo(args, env = {}) {
  const result = spawnSync(
    process.platform === 'win32' ? 'cargo.exe' : 'cargo',
    args,
    { cwd: project, stdio: 'inherit', env: { ...process.env, ...env } },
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

const TEMPLATES = ['vanilla', 'react', 'vue', 'svelte'];
const CDN_CSP =
  "default-src 'self'; script-src 'self' 'unsafe-inline' blob: https://esm.sh; " +
  "style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; " +
  "connect-src 'self' https://esm.sh; object-src 'none'; base-uri 'none'; " +
  "frame-ancestors 'none'; form-action 'none'";

function option(name) {
  const args = process.argv.slice(3);
  const index = args.findIndex((arg) => arg === name || arg.startsWith(`${name}=`));
  if (index === -1) return undefined;
  if (args[index].includes('=')) return args[index].split('=').slice(1).join('=');
  return args[index + 1];
}

function templateName() {
  const name = option('--template');
  if (name === undefined) {
    if (process.argv.includes('--template')) throw new Error('--template needs a value');
    return null;
  }
  if (!TEMPLATES.includes(name)) {
    throw new Error(`Unknown template "${name}". Available: ${TEMPLATES.join(', ')}`);
  }
  return name;
}

function writeIfMissing(file, content) {
  const destination = path.join(project, file);
  if (!fs.existsSync(destination)) {
    fs.writeFileSync(destination, content);
    console.log(`Created ${file}`);
  }
}

function init() {
  const template = templateName();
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
  if (template) {
    writeIfMissing(
      'index.html',
      fs.readFileSync(path.join(framework, 'template', 'templates', template, 'index.html'), 'utf8'),
    );
  } else {
    copyTemplateFile('index.html');
  }
  copyTemplateFile('ferron.d.ts');
  copyTemplateFile('jsconfig.json');
  if (!process.argv.includes('--no-config')) {
    let toml = fs.readFileSync(path.join(framework, 'template', 'config.toml'), 'utf8');
    if (template && template !== 'vanilla') {
      toml = `${toml.trimEnd()}\n# Allows the ES modules imported from esm.sh by this template.\ncsp = ${JSON.stringify(CDN_CSP)}\n`;
    }
    writeIfMissing('config.toml', toml);
  }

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
  ], { FERRON_DEV: '1' });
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
  ferron init [options]      Create a starter project
  ferron dev                 Start the application with hot reload
  ferron build               Build the app and Windows installer
  ferron test                Run Rust tests
  ferron --version, -v       Print the CLI version
  ferron --help, -h          Show this help

Options for init:
  --template <name>          vanilla | react | vue | svelte (default: empty page)
  --no-config                Do not create config.toml

Notes:
  dev reloads the window when HTML/CSS/JS files change (debug builds only).
  react/vue/svelte templates load ES modules from esm.sh and need network access.
  init also copies ferron.d.ts with types for window.ferron.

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
