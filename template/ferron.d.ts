// Type definitions for window.ferron (Ferron runtime).

interface FerronFileFilter {
  name: string;
  extensions: string[];
}

/** Options of `window.open`, with the same names as `[window]` in config.toml. */
interface FerronWindowOptions {
  title?: string;
  width?: number;
  height?: number;
  min_width?: number;
  min_height?: number;
  /** Set together with `max_height`. */
  max_width?: number;
  max_height?: number;
  x?: number;
  y?: number;
  center?: boolean;
  frame?: boolean;
  resizable?: boolean;
  minimizable?: boolean;
  maximizable?: boolean;
  maximized?: boolean;
  fullscreen?: boolean;
  always_on_top?: boolean;
  transparent?: boolean;
  show?: boolean;
  skip_taskbar?: boolean;
  /** Only the id of the calling window. */
  parent?: string;
  /** Needs `parent`; blocks it on Windows only. */
  modal?: boolean;
  /** `.png` or `.ico` path relative to the app folder. */
  icon?: string;
  shadow?: boolean;
  /** `hidden` has an effect on macOS only. */
  title_bar_style?: 'default' | 'hidden';
  /** `.html` path relative to the app folder. */
  page?: string;
  /** Windows 11 only. */
  rounded_corners?: boolean;
  /** Windows 11 22H2 only; needs `transparent`. */
  background_material?: 'none' | 'mica' | 'acrylic' | 'tabbed';
}

type FerronPathName =
  | 'userData'
  | 'documents'
  | 'temp'
  | 'appData'
  | 'home'
  | 'downloads';

/** Outer window rectangle (frame included) in logical pixels. */
interface FerronBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

interface FerronWindowInfo {
  id: string;
  title: string;
  focused: boolean;
  visible: boolean;
  maximized: boolean;
  bounds: FerronBounds | null;
}

/** Events about the window that receives them. */
interface FerronWindowEvents {
  close: { id: string };
  focus: { id: string };
  blur: { id: string };
  resize: { id: string; width: number; height: number };
  move: { id: string; x: number; y: number };
  maximize: { id: string };
  unmaximize: { id: string };
  'dom-ready': { id: string };
  'did-finish-load': { id: string; url: string };
  /** A notice only; cancel from Rust. */
  'will-navigate': { id: string; url: string };
  'new-window': { id: string; url: string };
}

/** Every built-in IPC method: `[params, result]`. */
interface FerronMethods {
  'app.info': [
    void,
    {
      name: string;
      identifier: string;
      runtime: string;
      server: string | null;
      html: string;
      platform: string;
      architecture: string;
    },
  ];
  'app.greet': [
    { name?: string } | void,
    { message: string; server: string | null; timestamp: number },
  ];
  'app.getPath': [{ name: FerronPathName }, string];

  'window.minimize': [void, null];
  'window.maximize': [void, boolean];
  'window.restore': [void, null];
  'window.isMaximized': [void, boolean];
  'window.hide': [void, null];
  'window.show': [void, null];
  'window.focus': [void, null];
  'window.setAlwaysOnTop': [{ value?: boolean }, null];
  'window.setTitle': [{ title: string }, null];
  'window.setSize': [{ width: number; height: number }, null];
  'window.center': [void, null];
  'window.setFullScreen': [{ value: boolean }, null];
  'window.isFullScreen': [void, boolean];
  'window.open': [FerronWindowOptions | void, string];
  'window.close': [void, null];
  'window.getAll': [void, FerronWindowInfo[]];
  'window.fromId': [{ id: string }, FerronWindowInfo | null];
  'window.getBounds': [{ id?: string } | void, FerronBounds];
  'window.setBounds': [Partial<FerronBounds> & { id?: string }, null];
  'window.setPreventClose': [{ value: boolean }, null];
  'window.setProgressBar': [
    { progress: number; mode?: 'normal' | 'indeterminate' | 'paused' | 'error' },
    null,
  ];
  'window.setOverlayIcon': [{ icon: string | null }, null];
  'window.loadURL': [{ page: string }, null];
  'window.reload': [void, null];
  'window.goBack': [void, null];
  'window.goForward': [void, null];
  'window.canGoBack': [void, boolean];
  'window.canGoForward': [void, boolean];
  'window.setZoomFactor': [{ factor: number }, null];
  'window.getZoomFactor': [void, number];
  'window.print': [void, null];

  'dialog.openFile': [
    {
      title?: string;
      defaultPath?: string;
      filters?: FerronFileFilter[];
      multiple?: boolean;
      directory?: boolean;
    } | void,
    { canceled: boolean; paths: string[] },
  ];
  'dialog.saveFile': [
    {
      title?: string;
      defaultPath?: string;
      defaultName?: string;
      filters?: FerronFileFilter[];
    } | void,
    { canceled: boolean; path: string | null },
  ];
  'dialog.message': [{ title?: string; message?: string } | void, null];
  'dialog.error': [{ title?: string; message?: string } | void, null];

  'shell.openExternal': [{ url: string }, null];
  'shell.openPath': [{ path: string }, null];
  'shell.showItemInFolder': [{ path: string }, null];

  'clipboard.readText': [void, string];
  'clipboard.writeText': [{ text: string }, null];

  'notification.show': [{ title: string; body?: string }, null];
}

interface FerronError extends Error {
  code: string;
}

interface Ferron {
  /** Calls a built-in method (typed) or a handler registered with `ipc::handle`. */
  invoke<M extends keyof FerronMethods>(
    method: M,
    ...params: FerronMethods[M][0] extends void
      ? [params?: undefined]
      : [params: FerronMethods[M][0]]
  ): Promise<FerronMethods[M][1]>;
  invoke<T = unknown>(method: string, params?: Record<string, unknown>): Promise<T>;
  /**
   * Sends a message to the Rust listeners of `channel` (`ipc::on`), without an
   * answer. The channel must be in `allowed_methods`.
   */
  send(channel: string, params?: unknown): void;
  /** Listens to window events, or to events sent from Rust with `app::emit`. */
  on<E extends keyof FerronWindowEvents>(
    event: E,
    callback: (payload: FerronWindowEvents[E]) => void,
  ): void;
  on<T = unknown>(event: string, callback: (payload: T) => void): void;
  /** Removes a listener, or every listener of `event` when no callback is given. */
  off<T = unknown>(event: string, callback?: (payload: T) => void): void;
  readonly platform: string;
}

interface Window {
  readonly ferron: Ferron;
}
