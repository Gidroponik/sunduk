const INSTALL_TABS = {
  installer: {
    cmd: 'iwr "https://github.com/Gidroponik/sunduk/releases/latest/download/Sunduk-windows-x64-setup.exe" -OutFile Sunduk-Setup.exe; .\\Sunduk-Setup.exe',
    hint: 'Or download <a id="direct-installer" href="https://github.com/Gidroponik/sunduk/releases/latest/download/Sunduk-windows-x64-setup.exe">Sunduk-windows-x64-setup.exe</a> directly (no admin needed) · <a href="https://github.com/Gidroponik/sunduk/releases/latest/download/SHA256SUMS.txt">SHA-256</a>',
  },
  cli: {
    cmd: 'iwr "https://github.com/Gidroponik/sunduk/releases/latest/download/Sunduk-windows-x64-portable.zip" -OutFile Sunduk.zip; Expand-Archive Sunduk.zip .; .\\Sunduk\\sunduk.exe --help',
    hint: 'The command line comes with the portable version. See <a href="#cli">CLI examples below</a>.',
  },
  source: {
    cmd: "git clone https://github.com/Gidroponik/sunduk.git && cd sunduk && cargo build --release -p sunduk-cli -p sunduk-native -p sunduk-shell",
    hint: "Requires rustup and Windows 10/11. Run <code>cargo test --workspace</code> to verify.",
  },
};

const cmdEl = document.getElementById("install-cmd");
const hintEl = document.getElementById("install-hint");
const copyBtn = document.getElementById("copy-btn");
const tabs = Array.from(document.querySelectorAll(".tab"));

let activeTab = "installer";

tabs.forEach((btn) => {
  btn.addEventListener("click", () => {
    const key = btn.getAttribute("data-tab");
    if (!key || !INSTALL_TABS[key]) return;
    activeTab = key;
    tabs.forEach((t) => {
      const selected = t === btn;
      t.classList.toggle("is-active", selected);
      t.setAttribute("aria-selected", selected ? "true" : "false");
    });
    cmdEl.textContent = INSTALL_TABS[key].cmd;
    hintEl.innerHTML = INSTALL_TABS[key].hint;
    copyBtn.textContent = "Copy";
  });
});

copyBtn.addEventListener("click", async () => {
  try {
    await navigator.clipboard.writeText(INSTALL_TABS[activeTab].cmd);
    copyBtn.textContent = "Copied";
    window.setTimeout(() => {
      copyBtn.textContent = "Copy";
    }, 1600);
  } catch {
    copyBtn.textContent = "Failed";
  }
});

// Gently hydrate latest release version & GitHub stars (falls back silently when offline)
fetch("https://api.github.com/repos/Gidroponik/sunduk")
  .then((r) => (r.ok ? r.json() : null))
  .then((repo) => {
    if (!repo || typeof repo.stargazers_count !== "number") return;
    const starsEl = document.getElementById("stars-text");
    if (starsEl) {
      const n = repo.stargazers_count;
      starsEl.textContent = n === 1 ? "1 star" : `${n.toLocaleString()} stars`;
    }
  })
  .catch(() => {});

fetch("https://api.github.com/repos/Gidroponik/sunduk/releases/latest")
  .then((r) => (r.ok ? r.json() : null))
  .then((rel) => {
    if (!rel || !rel.tag_name) return;
    const verEl = document.getElementById("nav-version");
    if (verEl) {
      verEl.textContent = rel.tag_name;
      if (rel.html_url) verEl.setAttribute("href", rel.html_url);
    }
  })
  .catch(() => {});
