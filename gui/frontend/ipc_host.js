// SPDX-License-Identifier: MPL-2.0
// SPDX-FileCopyrightText: 2026 Jonathan D.A. Jewell
//
// The one host function that State.affine declares: a call over Gossamer's IPC.
// AffineScript cannot name the bridge itself. Nothing is decided here.

// Gossamer adds its bridge when the document has loaded, which can be after this
// script has run, so the first calls wait for it.
const bridge = new Promise((resolve, reject) => {
  const started = performance.now();
  const look = () => {
    if (window.__gossamer_invoke) resolve(window.__gossamer_invoke);
    else if (performance.now() - started > 5000) reject(new Error("This page only works in the Reposystem window"));
    else setTimeout(look, 10);
  };
  look();
});

globalThis.ipc_invoke = (command, args, done) => {
  bridge
    .then((invoke) => invoke(command, JSON.parse(args)))
    .then((answer) => {
      // Gossamer hands over a command's error as an ordinary answer.
      if (typeof answer?.error === "string") throw new Error(answer.error);
      return answer;
    })
    .then(
      (answer) => done(true, JSON.stringify(answer ?? null)),
      (error) => done(false, error?.message ?? String(error)),
    );
};
