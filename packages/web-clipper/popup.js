const titleEl = document.getElementById("title");
const tagsEl = document.getElementById("tags");
const portEl = document.getElementById("port");
const tokenEl = document.getElementById("token");
const clipBtn = document.getElementById("clipBtn");
const statusEl = document.getElementById("status");

chrome.storage.local.get(["port", "token", "defaultTags"], (cfg) => {
  if (cfg.port) portEl.value = cfg.port;
  if (cfg.token) tokenEl.value = cfg.token;
  if (cfg.defaultTags) tagsEl.value = cfg.defaultTags;
});

chrome.tabs.query({ active: true, currentWindow: true }, ([tab]) => {
  if (tab && tab.title) {
    titleEl.value = tab.title;
  }
});

clipBtn.addEventListener("click", async () => {
  const port = Number(portEl.value) || 27123;
  const token = tokenEl.value.trim();
  if (!token) {
    statusEl.textContent = "请先从 Markia「设置 -> 浏览器剪藏桥接」复制 Token";
    return;
  }

  chrome.storage.local.set({ port, token, defaultTags: tagsEl.value.trim() });
  clipBtn.disabled = true;
  statusEl.textContent = "正在提取网页内容...";

  try {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    const [{ result }] = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      func: () => {
        const sel = window.getSelection();
        if (sel && sel.rangeCount > 0 && !sel.isCollapsed) {
          const box = document.createElement("div");
          box.appendChild(sel.getRangeAt(0).cloneContents());
          return { html: box.innerHTML, selection: sel.toString() };
        }
        const root =
          document.querySelector("article") ||
          document.querySelector("main") ||
          document.body;
        return { html: root ? root.innerHTML : "", selection: "" };
      },
    });

    const tags = tagsEl.value
      .split(/[,，\s]+/)
      .map((s) => s.trim())
      .filter(Boolean);

    const resp = await fetch(`http://127.0.0.1:${port}/api/v1/clip`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-Markia-Token": token,
      },
      body: JSON.stringify({
        title: titleEl.value.trim() || tab.title || "网页剪藏",
        url: tab.url || "",
        html: result?.html || "",
        selection: result?.selection || "",
        tags,
      }),
    });

    const data = await resp.json();
    if (!resp.ok || !data.ok) {
      throw new Error(data.error || `HTTP ${resp.status}`);
    }
    statusEl.textContent = `已保存至 ${data.path} ✓`;
  } catch (err) {
    statusEl.textContent = `剪藏失败: ${err.message || String(err)}`;
  } finally {
    clipBtn.disabled = false;
  }
});
