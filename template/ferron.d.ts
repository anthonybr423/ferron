// Type definitions for window.ferron (Ferron runtime).

interface FerronFileFilter {
  name: string;
  extensions: string[];
}

interface FerronWindowOptions {
  width?: number;
  height?: number;
  title?: string;
  frame?: boolean;
  resizable?: boolean;
  maximized?: boolean;
  fullscreen?: boolean;
  alwaysOnTop?: boolean;
  transparent?: boolean;
  center?: boolean;
  x?: number;
  y?: number;
  [option: string]: unknown;
}

type FerronPathName =
  | 'userData'
  | 'documents'
  | 'temp'
  | 'appData'
  | 'home'
  | 'downloads';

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
  'window.open': [FerronWindowOptions | void, string];
  'window.close': [void, null];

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
  /** Listens to events sent from Rust with `app::emit`. */
  on<T = unknown>(event: string, callback: (payload: T) => void): void;
  /** Removes a listener, or every listener of `event` when no callback is given. */
  off<T = unknown>(event: string, callback?: (payload: T) => void): void;
  readonly platform: string;
}

interface Window {
  readonly ferron: Ferron;
}
