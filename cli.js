#!/usr/bin/env node

const fs = require('node:fs');
const path = require('node:path');
const readline = require('node:readline');
const { spawnSync } = require('node:child_process');

const framework = __dirname;
const project = process.cwd();
const command = process.argv[2];

// Only the packager needs these; build scripts and the app must not see them.
const SECRETS = ['FERRON_UPDATE_KEY', 'FERRON_SIGN_PASSWORD'];

function run(program, args, env) {
  const result = spawnSync(program, args, { cwd: project, stdio: 'inherit', env });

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

function cargo(args, extra = {}) {
  const env = { ...process.env, ...extra };
  for (const name of SECRETS) delete env[name];
  return run('cargo', args, env);
}

const useColor = Boolean(process.stdout.isTTY) && !process.env.NO_COLOR;
const paint = (code, text) => (useColor ? `\x1b[${code}m${text}\x1b[0m` : text);
const bold = (text) => paint('1', text);
const dim = (text) => paint('2', text);
const green = (text) => paint('32', text);
const cyan = (text) => paint('36', text);
const created = (file) => console.log(`  ${green('✔')} ${file}`);

function copyTemplateFile(file) {
  const destination = path.join(project, file);
  if (!fs.existsSync(destination)) {
    fs.copyFileSync(path.join(framework, 'template', file), destination);
    created(file);
  }
}

// Listed in the order of the interactive menu.
const TEMPLATE_LABELS = {
  react: 'React',
  vanilla: 'Vanilla',
  vue: 'Vue',
  'react-ts': 'React + TypeScript',
  svelte: 'Svelte',
};
const TEMPLATES = Object.keys(TEMPLATE_LABELS);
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

const TEMPLATE_STYLES = {
  react: ['36', 'components with hooks'],
  vanilla: ['33', 'plain HTML and JavaScript'],
  vue: ['32', 'render functions'],
  'react-ts': ['34', 'React with types'],
  svelte: ['31', 'runes, compiled in the app'],
};

function banner() {
  const { version } = require('./package.json');
  console.log(`\n  ${bold('◉ Ferron')} ${dim(`v${version}`)}\n  ${dim('Write Rust. Ship a window.')}\n`);
}

/** Arrow-key menu (or 1-5). Resolves to a template name, or null on Esc/Ctrl+C. */
function selectTemplate() {
  const { stdin, stdout } = process;
  let selected = 0;
  let lines = 0;

  const erase = () => {
    if (lines) readline.moveCursor(stdout, 0, -lines);
    readline.clearScreenDown(stdout);
  };
  const render = () => {
    erase();
    const rows = TEMPLATES.map((name, index) => {
      const [color, hint] = TEMPLATE_STYLES[name];
      const label = TEMPLATE_LABELS[name].padEnd(20);
      return index === selected
        ? `  ${paint(color, '❯')} ${paint(`1;${color}`, label)}${dim(hint)}`
        : `    ${dim(label)}`;
    });
    const output = [
      `${cyan('◆')} ${bold('Which front end?')}`,
      ...rows,
      dim('  ↑↓ move · 1-5 pick · enter confirm · esc cancel'),
    ];
    stdout.write(`${output.join('\n')}\n`);
    lines = output.length;
  };

  return new Promise((resolve) => {
    const finish = (value) => {
      stdin.removeListener('keypress', onKey);
      stdin.setRawMode(false);
      stdin.pause();
      erase();
      if (value) {
        const color = TEMPLATE_STYLES[value][0];
        stdout.write(`${green('✔')} ${bold('Front end:')} ${paint(color, TEMPLATE_LABELS[value])}\n\n`);
      }
      stdout.write('\x1b[?25h');
      resolve(value);
    };
    const onKey = (text, key = {}) => {
      if (key.name === 'escape' || (key.ctrl && key.name === 'c')) return finish(null);
      if (key.name === 'return' || key.name === 'enter') return finish(TEMPLATES[selected]);
      const number = Number(text);
      if (number >= 1 && number <= TEMPLATES.length) return finish(TEMPLATES[number - 1]);
      if (key.name === 'up') selected = (selected + TEMPLATES.length - 1) % TEMPLATES.length;
      else if (key.name === 'down') selected = (selected + 1) % TEMPLATES.length;
      else return undefined;
      return render();
    };

    readline.emitKeypressEvents(stdin);
    stdin.setRawMode(true);
    stdin.on('keypress', onKey);
    stdin.resume();
    stdout.write('\x1b[?25l');
    render();
  });
}

function writeIfMissing(file, content) {
  const destination = path.join(project, file);
  if (fs.existsSync(destination)) return false;
  fs.writeFileSync(destination, content);
  created(file);
  return true;
}

function readPackageJson() {
  const file = path.join(project, 'package.json');
  if (!fs.existsSync(file)) return null;
  try {
    return JSON.parse(fs.readFileSync(file, 'utf8').replace(/^\uFEFF/, ''));
  } catch (error) {
    throw new Error(`package.json is not valid JSON: ${error.message}`);
  }
}

function defaultPackageName() {
  const name = path.basename(project).toLowerCase()
    .replace(/[^a-z0-9._-]+/g, '-')
    .replace(/^[._-]+|[._-]+$/g, '');
  return name || 'ferron-app';
}

async function init() {
  const bare = process.argv.includes('--bare');
  let template = templateName();
  if (bare && template) throw new Error('--bare copies only config/; it cannot be used with --template.');
  const runtime = path.join(framework, 'config');
  const destination = path.join(project, 'config');
  if (fs.existsSync(destination)) {
    throw new Error('A config directory already exists. Refusing to overwrite it.');
  }

  // Read first: an invalid package.json must not leave a half-created project.
  const existingPackage = bare ? null : readPackageJson();

  // Ask before creating anything, so cancelling leaves the folder untouched.
  if (!bare && !template && process.stdin.isTTY && process.stdout.isTTY) {
    banner();
    template = await selectTemplate();
    if (!template) {
      console.log('Cancelled. Nothing was created.');
      return 130;
    }
  }

  fs.cpSync(runtime, destination, {
    recursive: true,
    filter: (source) => !path.relative(runtime, source).startsWith(`target${path.sep}`),
  });
  created(`config/ ${dim('(Rust runtime)')}`);
  if (bare) {
    if (!fs.existsSync(path.join(project, 'main.rs'))) {
      console.log('\nAdd a main.rs with fn main() next to config/: the app does not build without it.');
    }
    return 0;
  }
  copyTemplateFile('main.rs');
  const warnings = [];
  const usesCdn = Boolean(template) && template !== 'vanilla';
  const configPath = path.join(project, 'config.toml');
  const hadConfig = fs.existsSync(configPath);
  if (template) {
    const source = path.join(framework, 'template', 'templates', template);
    for (const file of fs.readdirSync(source)) {
      if (!writeIfMissing(file, fs.readFileSync(path.join(source, file)))) {
        warnings.push(`${file} already exists and was kept: the ${template} template version was not written.`);
      }
    }
  } else {
    copyTemplateFile('index.html');
  }
  // The starter page shows it, and a root icon.ico is also the icon of the packaged app.
  writeIfMissing('icon.ico', fs.readFileSync(path.join(runtime, 'icon.ico')));
  copyTemplateFile('ferron.d.ts');
  copyTemplateFile('jsconfig.json');
  const noConfig = process.argv.includes('--no-config');
  if (usesCdn) {
    const fix = `Add this under [security] in config.toml:\n  csp = ${JSON.stringify(CDN_CSP)}`;
    if (hadConfig && !fs.readFileSync(configPath, 'utf8').includes('https://esm.sh')) {
      warnings.push(`config.toml already exists and was not changed; its CSP may block esm.sh. ${fix}`);
    } else if (!hadConfig && noConfig) {
      warnings.push(`--no-config keeps the default CSP, which blocks the esm.sh modules of this template. ${fix}`);
    }
  }
  if (!noConfig) {
    let toml = fs.readFileSync(path.join(framework, 'template', 'config.toml'), 'utf8');
    if (template && template !== 'vanilla') {
      toml = `${toml.trimEnd()}\n# Allows the ES modules imported from esm.sh by this template.\ncsp = ${JSON.stringify(CDN_CSP)}\n`;
    }
    writeIfMissing('config.toml', toml);
  }

  const packageJson = existingPackage
    ?? { name: defaultPackageName(), version: '0.1.0', private: true };
  packageJson.scripts = {
    ...packageJson.scripts,
    dev: 'ferron dev',
    build: 'ferron build',
    test: 'ferron test',
  };
  fs.writeFileSync(path.join(project, 'package.json'), `${JSON.stringify(packageJson, null, 2)}\n`);
  if (!existingPackage) created('package.json');

  const installed = ['dependencies', 'devDependencies']
    .some((field) => packageJson[field]?.['@anthonydev/ferron']);
  console.log(`\n${green('✔')} ${bold('Ferron project created.')} Next:\n`);
  if (!installed) console.log(`  ${cyan('npm install -D @anthonydev/ferron')}`);
  console.log(`  ${cyan('npm run dev')}     ${dim('start the app (the first build takes a while)')}`);
  console.log(`  ${cyan('npm run build')}   ${dim('create the installer')}`);
  for (const warning of warnings) console.warn(`\nWarning: ${warning}`);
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
  const packageJson = readPackageJson();
  if (!packageJson) {
    throw new Error('package.json was not found. Create it (npm init -y) before running ferron build.');
  }
  if (typeof packageJson.name !== 'string' || !packageJson.name.trim()) {
    throw new Error('package.json needs a "name" to package the application.');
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
  // Run directly, not through `cargo run`, so only it receives the secrets.
  const packager = path.join(
    project, 'config', 'target', 'release',
    process.platform === 'win32' ? 'ferron-package.exe' : 'ferron-package',
  );
  return run(packager, ['--target', target], process.env);
}

function test() {
  return cargo(['test', '--manifest-path', 'config/Cargo.toml']);
}

function help() {
  console.log(`Ferron ${require('./package.json').version}

Usage:
  ferron init [options]      Create a starter project
  ferron dev                 Start the application with hot reload
  ferron build [--target t]  Package the app for this OS (windows: NSIS installer,
                             linux: .deb, macos: .app); t = windows|linux|macos
  ferron test                Run Rust tests
  ferron --version, -v       Print the CLI version
  ferron --help, -h          Show this help

Options for init:
  --template <name>          react | vanilla | vue | react-ts | svelte
                             Without it, a FrontEnd menu is shown (arrows, Enter,
                             Esc cancels); without a terminal, an empty page
  --no-config                Do not create config.toml
  --bare                     Copy only the config/ folder (Rust runtime)

Notes:
  dev reloads the window when HTML/CSS/JS files change (debug builds only).
  react/react-ts/vue/svelte templates load ES modules from esm.sh and need network access.
  react-ts compiles App.tsx in the browser.
  init also copies ferron.d.ts with types for window.ferron.

Requirements:
  Node.js 18 or newer
  Rust and Cargo from https://rustup.rs`);
  return 0;
}

async function main() {
  switch (command) {
    case 'init':
      process.exitCode = await init();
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
}

main().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
