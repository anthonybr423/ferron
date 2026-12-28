// Relative imports are not supported without a bundler: keep the code in this
// file and add packages to the import map in index.html.
import React, { useState } from 'react';
import { createRoot } from 'react-dom/client';

function App() {
  const [message, setMessage] = useState<string>('');

  const greet = async (): Promise<void> => {
    const result = await window.ferron.invoke('app.greet', { name: 'React + TypeScript' });
    setMessage(result.message);
  };

  return (
    <main>
      <h1>Ferron + React + TypeScript</h1>
      <button onClick={greet}>Call Rust</button>
      <p>{message}</p>
    </main>
  );
}

createRoot(document.getElementById('root')!).render(<App />);
