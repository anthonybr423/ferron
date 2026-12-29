// Relative imports are not supported without a bundler: keep the code in this
// file and add packages to the import map in index.html.
import React, { useEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';

function App() {
  const [count, setCount] = useState<number>(0);
  const [log, setLog] = useState<string>('Waiting for Rust…');
  const [info, setInfo] = useState<string>('Ferron');

  // JS -> Rust: invoke() runs the handler registered in main.rs.
  const call = async (method: string): Promise<void> => {
    try {
      const value = (await window.ferron.invoke(method)) as number;
      setCount(value);
      setLog(`JS invoke('${method}') → Rust answered ${value}`);
    } catch (error) {
      setLog(window.ferron ? `${method} failed: ${(error as Error).message}` : 'Open this page with "ferron dev" to talk to Rust.');
    }
  };

  useEffect(() => {
    call('counter.get');
    window.ferron
      ?.invoke('app.info')
      .then((app: any) => setInfo(`${app.name} · ${app.runtime}`))
      .catch(() => {});
  }, []);

  return (
    <>
      <main>
        <div className="logos">
          <img className="logo" src="icon.ico" alt="Ferron logo" />
          <span>+</span>
          <img className="framework" src="react.svg" alt="React logo" />
          <span>+</span>
          <img className="framework" src="typescript.svg" alt="TypeScript logo" />
        </div>
        <h1>Write Rust.<br /><span>Ship with React.</span></h1>
        <p>The button asks Rust to count. Edit <code>main.rs</code> or <code>App.tsx</code>.</p>
        <button type="button" onClick={() => call('counter.increment')}>Count is {count}</button>
        <output>{log}</output>
      </main>
      <footer>
        <span>{info}</span>
        <span>Docs: github.com/anthonybr423/ferron</span>
      </footer>
    </>
  );
}

createRoot(document.getElementById('root')!).render(<App />);
