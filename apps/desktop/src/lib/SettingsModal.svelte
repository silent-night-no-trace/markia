<script lang="ts">
  import { Dialog } from "bits-ui";
  import { Copy, ExternalLink, FolderOpen, ShieldCheck, Sparkles, X } from "lucide-svelte";
  import type {
    AiConfig,
    GitHubDeviceCodeResponse,
    GitHubDevicePollOutcome,
    ImageAssetSettings,
    KeywordSettings,
    SyncBackendKind,
    UnifiedSyncConfig,
    WebClipperSettings,
  } from "./types";

  interface Props {
    open: boolean;
    vaultRoot: string;
    imageSettings: ImageAssetSettings;
    unifiedSyncConfig: UnifiedSyncConfig;
    clipperSettings: WebClipperSettings;
    keywordSettings: KeywordSettings;
    aiConfig: AiConfig;
    embeddingBusy: boolean;
    embeddingStatus: string;
    onclose: () => void;
    onpickdirectory: (initialDir?: string, prompt?: string) => Promise<string | null>;
    onswitchvault: (rootPath: string) => Promise<void>;
    onsaveimages: (settings: ImageAssetSettings) => Promise<void>;
    onsaveunifiedsync: (cfg: UnifiedSyncConfig) => Promise<void>;
    onsaveclipper: (settings: WebClipperSettings) => Promise<void>;
    onsavekeywords: (settings: KeywordSettings) => Promise<void>;
    onsaveai: (cfg: AiConfig) => Promise<void>;
    onbuildembeddings: () => Promise<string>;
    onstartgithubdevice: (clientId: string) => Promise<GitHubDeviceCodeResponse>;
    onpollgithubdevice: (clientId: string, deviceCode: string) => Promise<GitHubDevicePollOutcome>;
    onopenexternalurl: (url: string) => Promise<void>;
  }

  let {
    open = $bindable(false),
    vaultRoot,
    imageSettings,
    unifiedSyncConfig,
    clipperSettings,
    keywordSettings,
    aiConfig,
    embeddingBusy,
    embeddingStatus,
    onclose,
    onpickdirectory,
    onswitchvault,
    onsaveimages,
    onsaveunifiedsync,
    onsaveclipper,
    onsavekeywords,
    onsaveai,
    onbuildembeddings,
    onstartgithubdevice,
    onpollgithubdevice,
    onopenexternalurl,
  }: Props = $props();

  let draftVaultRoot = $state("");
  let draftImages = $state<ImageAssetSettings>({
    save_mode: "sibling_assets",
    custom_dir: "",
    prefer_relative_path: true,
    auto_follow_note_rename: true,
  });
  let draftSync = $state<UnifiedSyncConfig>({
    backend: "webdav",
    enabled: false,
    device_name: "Markia-Desktop",
    e2ee_enabled: false,
    e2ee_passphrase: "",
    webdav_base_url: "",
    webdav_username: "",
    webdav_password: "",
    s3_endpoint: "",
    s3_region: "auto",
    s3_bucket: "",
    s3_prefix: "",
    s3_access_key_id: "",
    s3_secret_access_key: "",
    s3_force_path_style: true,
    github_api_base_url: "https://api.github.com",
    github_owner: "",
    github_repo: "",
    github_branch: "main",
    github_prefix: "",
    github_token: "",
    github_oauth_client_id: "",
  });
  let draftClipper = $state<WebClipperSettings>({
    enabled: false,
    port: 27123,
    target_folder: "clips",
    auth_token: "",
  });
  let draftKw = $state<KeywordSettings>({
    local_keyword_extract: true,
    ai_auto_keyword_extract: false,
    write_keywords_to_frontmatter: false,
  });
  let draftAi = $state<AiConfig>({
    enabled: false,
    base_url: "",
    api_key: "",
    model: "gpt-4o-mini",
    embedding_model: "",
    auto_background_organize: false,
  });

  let saving = $state(false);
  let feedback = $state("");

  // GitHub Device Flow transient state
  let deviceFlow = $state.raw<GitHubDeviceCodeResponse | null>(null);
  let deviceFlowStatus = $state("");
  let deviceFlowPolling = $state(false);

  $effect(() => {
    if (open) {
      draftVaultRoot = vaultRoot;
      draftImages = { ...imageSettings };
      draftSync = { ...unifiedSyncConfig };
      draftClipper = { ...clipperSettings };
      draftKw = { ...keywordSettings };
      draftAi = { ...aiConfig };
      feedback = "";
      deviceFlow = null;
      deviceFlowStatus = "";
      deviceFlowPolling = false;
    }
  });

  const backendTabs: Array<{ id: SyncBackendKind; label: string }> = [
    { id: "webdav", label: "WebDAV" },
    { id: "s3", label: "S3 / Cloudflare R2 / OSS" },
    { id: "github", label: "GitHub 私有仓库" },
  ];

  async function browseVaultDir() {
    const picked = await onpickdirectory(draftVaultRoot, "选择本地 Markdown 笔记库文件夹");
    if (picked) {
      draftVaultRoot = picked;
    }
  }

  async function browseCustomImageDir() {
    const picked = await onpickdirectory(
      draftImages.custom_dir || "/usr/local/develop/markdown-source-image",
      "选择自定义固定图片存储文件夹"
    );
    if (picked) {
      draftImages.custom_dir = picked;
      draftImages.save_mode = "custom_dir";
    }
  }

  async function launchGitHubDeviceAuth() {
    const cid = draftSync.github_oauth_client_id.trim();
    if (!cid) {
      deviceFlowStatus = "请先填写 GitHub OAuth App Client ID（或直接填入 Personal Access Token）";
      return;
    }
    deviceFlowStatus = "正在请求 GitHub 设备授权码...";
    try {
      const codeResp = await onstartgithubdevice(cid);
      deviceFlow = codeResp;
      deviceFlowPolling = true;
      deviceFlowStatus = `请在浏览器输入授权码 ${codeResp.user_code} 完成确认...`;
      if (navigator.clipboard) {
        void navigator.clipboard.writeText(codeResp.user_code);
      }
      await onopenexternalurl(codeResp.verification_uri);

      let waitSec = Math.max(5, codeResp.interval || 5);
      const deadline = Date.now() + codeResp.expires_in * 1000;
      while (open && deviceFlowPolling && Date.now() < deadline) {
        await new Promise((r) => setTimeout(r, waitSec * 1000));
        if (!open || !deviceFlowPolling) break;
        const outcome = await onpollgithubdevice(cid, codeResp.device_code);
        if (outcome.status === "authorized") {
          draftSync.github_token = outcome.access_token;
          deviceFlowStatus = "GitHub Device Flow 授权成功，Access Token 已填入 ✓";
          deviceFlowPolling = false;
          deviceFlow = null;
          return;
        }
        if (outcome.status === "pending") {
          if (outcome.interval_hint) waitSec = outcome.interval_hint;
          continue;
        }
        if (outcome.status === "expired") {
          deviceFlowStatus = "授权码已过期，请重新点击发起授权";
          deviceFlowPolling = false;
          return;
        }
        if (outcome.status === "denied") {
          deviceFlowStatus = `授权未通过: ${outcome.message}`;
          deviceFlowPolling = false;
          return;
        }
      }
    } catch (err) {
      deviceFlowStatus = `Device Flow 错误: ${String(err)}`;
      deviceFlowPolling = false;
    }
  }

  async function copyClipperToken() {
    if (!draftClipper.auth_token || !navigator.clipboard) return;
    await navigator.clipboard.writeText(draftClipper.auth_token);
    feedback = "已复制剪藏鉴权 Token ✓";
  }

  async function copyClipperBookmarklet() {
    if (!navigator.clipboard) return;
    const port = draftClipper.port || 27123;
    const tok = draftClipper.auth_token;
    const bm = `javascript:(function(){var s=window.getSelection();var h='';if(s&&s.rangeCount>0&&!s.isCollapsed){var d=document.createElement('div');d.appendChild(s.getRangeAt(0).cloneContents());h=d.innerHTML;}else{var r=document.querySelector('article')||document.querySelector('main')||document.body;h=r?r.innerHTML:'';}fetch('http://127.0.0.1:${port}/api/v1/clip',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({token:'${tok}',title:document.title,url:location.href,html:h})}).then(function(r){return r.json();}).then(function(j){alert(j.ok?'已剪藏至 Markia: '+j.path:'剪藏失败: '+j.error);}).catch(function(e){alert('无法连接本地 Markia: '+e);});})();`;
    await navigator.clipboard.writeText(bm);
    feedback = "已复制网页剪藏书签脚本（粘贴为浏览器书签网址即可一键剪藏） ✓";
  }

  async function handleBuildVectorsNow() {
    saving = true;
    try {
      await onsaveai({ ...draftAi });
      const msg = await onbuildembeddings();
      feedback = msg;
    } finally {
      saving = false;
    }
  }

  async function handleSave() {
    if (draftImages.save_mode === "custom_dir" && !draftImages.custom_dir.trim()) {
      feedback = "选择“自定义固定目录”时，请填写或浏览指定图片文件夹路径";
      return;
    }
    saving = true;
    feedback = "";
    deviceFlowPolling = false;
    try {
      if (draftVaultRoot.trim() && draftVaultRoot.trim() !== vaultRoot) {
        await onswitchvault(draftVaultRoot.trim());
      }
      await onsaveimages({ ...draftImages, custom_dir: draftImages.custom_dir.trim() });
      await onsaveunifiedsync({ ...draftSync });
      await onsaveclipper({ ...draftClipper });
      await onsavekeywords({ ...draftKw });
      await onsaveai({ ...draftAi });
      feedback = "配置已加密保存";
      setTimeout(() => {
        open = false;
        onclose();
      }, 300);
    } catch (err) {
      feedback = `保存失败: ${String(err)}`;
    } finally {
      saving = false;
    }
  }
</script>

<Dialog.Root
  bind:open
  onOpenChange={(next) => {
    if (!next) {
      deviceFlowPolling = false;
      onclose();
    }
  }}
>
  <Dialog.Portal>
    <Dialog.Overlay class="fixed inset-0 z-50 bg-black/45 backdrop-blur-[2px]" />
    <Dialog.Content
      class="bg-canvas border-subtle fixed top-1/2 left-1/2 z-50 max-h-[86vh] w-[calc(100%-2rem)] max-w-xl -translate-x-1/2 -translate-y-1/2 overflow-y-auto rounded-xl border p-5 shadow-2xl outline-none"
    >
      <div class="mb-4 flex items-center justify-between">
        <Dialog.Title class="text-sm font-semibold">Markia 偏好设置</Dialog.Title>
        <Dialog.Close
          onclick={() => {
            deviceFlowPolling = false;
            onclose();
          }}
          class="hover:bg-hover rounded p-1"
        >
          <X class="h-4 w-4" />
        </Dialog.Close>
      </div>

      <div class="space-y-5 text-xs">
        <!-- 1. Local Vault Path -->
        <section class="space-y-2">
          <h3 class="font-semibold">本地笔记目录（Vault）</h3>
          <div class="flex items-center gap-1.5">
            <input
              type="text"
              bind:value={draftVaultRoot}
              placeholder="本地 Markdown 文件夹绝对路径"
              class="border-subtle flex-1 rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
            />
            <button
              type="button"
              onclick={() => void browseVaultDir()}
              class="border-subtle hover:bg-hover flex shrink-0 items-center gap-1 rounded-md border px-2.5 py-1.5"
            >
              <FolderOpen class="h-3.5 w-3.5" />
              <span>浏览...</span>
            </button>
          </div>
          <p class="text-muted flex items-center gap-1.5">
            <ShieldCheck class="text-accent h-3.5 w-3.5 shrink-0" />
            <span>
              目录保持 100% 纯净 `.md`（SQLite WAL 索引与密钥隔离于系统缓存目录，安全兼容 iCloud / OneDrive / Git）。
            </span>
          </p>
        </section>

        <!-- 2. Image & Attachment Anti-Cleanup Storage Strategy -->
        <section class="border-subtle space-y-2.5 border-t pt-4">
          <h3 class="font-semibold">图片与附件存储策略（防系统清理设计）</h3>

          <label class="border-subtle hover:bg-hover/40 flex cursor-pointer items-start gap-2 rounded-lg border p-2.5">
            <input
              type="radio"
              name="cfg-img-mode"
              value="sibling_assets"
              bind:group={draftImages.save_mode}
              class="mt-0.5"
            />
            <div>
              <strong>Typora 经典同级子目录 <code class="font-mono">./&lt;笔记名&gt;.assets/</code>（默认推荐）</strong>
              <span class="text-muted mt-0.5 block">
                粘贴或归档图片一步直存到你自己的笔记库目录内（脱离 `Application Support`，防清理误删），写入相对路径并参与多端加密同步。
              </span>
            </div>
          </label>

          <label class="border-subtle hover:bg-hover/40 flex cursor-pointer items-start gap-2 rounded-lg border p-2.5">
            <input
              type="radio"
              name="cfg-img-mode"
              value="vault_assets"
              bind:group={draftImages.save_mode}
              class="mt-0.5"
            />
            <div>
              <strong>笔记库统一目录 <code class="font-mono">assets/&lt;YYYYMM&gt;/</code></strong>
              <span class="text-muted mt-0.5 block">
                集中保存在当前笔记库根目录下的 `assets/` 子文件夹，保持同级列表简洁。
              </span>
            </div>
          </label>

          <div class="border-subtle rounded-lg border p-2.5">
            <label class="flex cursor-pointer items-start gap-2">
              <input
                type="radio"
                name="cfg-img-mode"
                value="custom_dir"
                bind:group={draftImages.save_mode}
                class="mt-0.5"
              />
              <div>
                <strong>一步直存自定义固定目录</strong>
                <span class="text-muted mt-0.5 block">
                  粘贴截图直接写入指定目录（如 `/usr/local/develop/markdown-source-image`），无需二次复制。
                </span>
              </div>
            </label>
            <div class="mt-2 flex items-center gap-1.5 pl-5">
              <input
                type="text"
                bind:value={draftImages.custom_dir}
                onfocus={() => (draftImages.save_mode = "custom_dir")}
                placeholder="/usr/local/develop/markdown-source-image"
                class="border-subtle flex-1 rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
              />
              <button
                type="button"
                onclick={() => void browseCustomImageDir()}
                class="border-subtle hover:bg-hover flex shrink-0 items-center gap-1 rounded-md border px-2.5 py-1.5"
              >
                <FolderOpen class="h-3.5 w-3.5" />
                <span>浏览...</span>
              </button>
            </div>
          </div>

          <label class="flex cursor-pointer items-center gap-2 pt-1">
            <input type="checkbox" bind:checked={draftImages.auto_follow_note_rename} />
            <span>重命名或移动笔记时，自动联动改名同级 `.assets` 目录并修正笔记内图片相对链接</span>
          </label>
        </section>

        <!-- 3. BYOS Multi-Cloud Sync (WebDAV / S3 / R2 / GitHub) -->
        <section class="border-subtle space-y-2.5 border-t pt-4">
          <div class="flex items-center justify-between">
            <h3 class="font-semibold">多云开放同步（BYOS · 三方合并防冲突）</h3>
            <label class="flex cursor-pointer items-center gap-1.5">
              <input type="checkbox" bind:checked={draftSync.enabled} />
              <span>启用云同步</span>
            </label>
          </div>

          <div class="border-subtle grid grid-cols-3 gap-1 rounded-lg border p-1">
            {#each backendTabs as tab (tab.id)}
              <button
                type="button"
                onclick={() => (draftSync.backend = tab.id)}
                class={`rounded-md py-1.5 text-center font-medium transition-colors ${draftSync.backend === tab.id ? "bg-accent text-white" : "hover:bg-hover"}`}
              >
                {tab.label}
              </button>
            {/each}
          </div>

          {#if draftSync.backend === "webdav"}
            <input
              type="text"
              bind:value={draftSync.webdav_base_url}
              placeholder="WebDAV 服务器地址（支持坚果云 / Nextcloud / NAS / AList）"
              class="border-subtle w-full rounded-md border bg-transparent px-2.5 py-1.5 outline-none"
            />
            <div class="grid grid-cols-2 gap-2">
              <input
                type="text"
                bind:value={draftSync.webdav_username}
                placeholder="账号 / 用户名"
                class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 outline-none"
              />
              <input
                type="password"
                bind:value={draftSync.webdav_password}
                placeholder="应用专用密码"
                class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 outline-none"
              />
            </div>
          {:else if draftSync.backend === "s3"}
            <input
              type="text"
              bind:value={draftSync.s3_endpoint}
              placeholder="S3 Endpoint（如 https://<account>.r2.cloudflarestorage.com 或阿里云 OSS）"
              class="border-subtle w-full rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
            />
            <div class="grid grid-cols-3 gap-2">
              <input
                type="text"
                bind:value={draftSync.s3_bucket}
                placeholder="Bucket 名称"
                class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 outline-none"
              />
              <input
                type="text"
                bind:value={draftSync.s3_region}
                placeholder="Region (R2 填 auto)"
                class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
              />
              <input
                type="text"
                bind:value={draftSync.s3_prefix}
                placeholder="可选目录前缀"
                class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
              />
            </div>
            <div class="grid grid-cols-2 gap-2">
              <input
                type="text"
                bind:value={draftSync.s3_access_key_id}
                placeholder="Access Key ID"
                class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
              />
              <input
                type="password"
                bind:value={draftSync.s3_secret_access_key}
                placeholder="Secret Access Key"
                class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
              />
            </div>
            <label class="flex cursor-pointer items-center gap-2">
              <input type="checkbox" bind:checked={draftSync.s3_force_path_style} />
              <span>使用 Path-Style 寻址（Cloudflare R2 / MinIO 推荐开启，阿里云 OSS 可取消勾选）</span>
            </label>
          {:else}
            <div class="grid grid-cols-3 gap-2">
              <input
                type="text"
                bind:value={draftSync.github_owner}
                placeholder="Owner（用户名或组织）"
                class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
              />
              <input
                type="text"
                bind:value={draftSync.github_repo}
                placeholder="私有仓库名 (Repo)"
                class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
              />
              <input
                type="text"
                bind:value={draftSync.github_branch}
                placeholder="分支 (默认 main)"
                class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
              />
            </div>
            <div class="grid grid-cols-2 gap-2">
              <input
                type="text"
                bind:value={draftSync.github_prefix}
                placeholder="仓库内可选子目录前缀"
                class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
              />
              <input
                type="text"
                bind:value={draftSync.github_api_base_url}
                placeholder="https://api.github.com"
                class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
              />
            </div>
            <input
              type="password"
              bind:value={draftSync.github_token}
              placeholder="GitHub Fine-grained PAT / Access Token（或通过下方 Device Flow 获取）"
              class="border-subtle w-full rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
            />
            <div class="border-subtle bg-sidebar/50 space-y-2 rounded-lg border p-2.5">
              <div class="flex items-center gap-1.5">
                <input
                  type="text"
                  bind:value={draftSync.github_oauth_client_id}
                  placeholder="可选：GitHub OAuth App Client ID（用于免密 Device Flow 登录）"
                  class="border-subtle flex-1 rounded-md border bg-transparent px-2 py-1 font-mono outline-none"
                />
                <button
                  type="button"
                  disabled={deviceFlowPolling}
                  onclick={() => void launchGitHubDeviceAuth()}
                  class="border-subtle hover:bg-hover flex shrink-0 items-center gap-1 rounded-md border px-2.5 py-1 font-medium disabled:opacity-50"
                >
                  <ExternalLink class="h-3 w-3" />
                  <span>{deviceFlowPolling ? "等待授权..." : "浏览器授权"}</span>
                </button>
              </div>
              {#if deviceFlow}
                <div class="text-accent font-mono text-[11px]">
                  设备授权码：<strong>{deviceFlow.user_code}</strong>（已自动复制，请在打开的 GitHub 页面粘贴确认）
                </div>
              {/if}
              {#if deviceFlowStatus}
                <div class="text-muted text-[11px]">{deviceFlowStatus}</div>
              {/if}
            </div>
          {/if}

          <input
            type="text"
            bind:value={draftSync.device_name}
            placeholder="当前设备名称（用于同段落冲突副本命名）"
            class="border-subtle w-full rounded-md border bg-transparent px-2.5 py-1.5 outline-none"
          />
          <label class="flex cursor-pointer items-center gap-2 pt-0.5">
            <input type="checkbox" bind:checked={draftSync.e2ee_enabled} />
            <span>启用端到端加密（XChaCha20-Poly1305 + Argon2id，云端仅存密文）</span>
          </label>
          {#if draftSync.e2ee_enabled}
            <input
              type="password"
              bind:value={draftSync.e2ee_passphrase}
              placeholder="主加密口令（跨设备保持一致，请妥善保管）"
              class="border-subtle w-full rounded-md border bg-transparent px-2.5 py-1.5 outline-none"
            />
          {/if}
        </section>

        <!-- 4. BYOK AI & Quantized Vector Hybrid Search -->
        <section class="border-subtle space-y-2.5 border-t pt-4">
          <div class="flex items-center justify-between">
            <h3 class="font-semibold">开放 AI 与语义向量检索（BYOK / 本地 Ollama）</h3>
            <label class="flex cursor-pointer items-center gap-1.5">
              <input type="checkbox" bind:checked={draftAi.enabled} />
              <span>启用</span>
            </label>
          </div>
          <input
            type="text"
            bind:value={draftAi.base_url}
            placeholder="OpenAI 兼容 API Base URL（含 /v1，如 http://127.0.0.1:11434/v1）"
            class="border-subtle w-full rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
          />
          <div class="grid grid-cols-2 gap-2">
            <input
              type="password"
              bind:value={draftAi.api_key}
              placeholder="API Key（本地 Ollama 可留空）"
              class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 outline-none"
            />
            <input
              type="text"
              bind:value={draftAi.model}
              placeholder="对话模型（如 gpt-4o-mini / qwen2.5）"
              class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 outline-none"
            />
          </div>

          <div class="flex items-center gap-1.5">
            <input
              type="text"
              bind:value={draftAi.embedding_model}
              placeholder="可选 Embedding 向量模型（如 text-embedding-3-small / nomic-embed-text，留空则用内置离线 256 维向量）"
              class="border-subtle flex-1 rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
            />
            <button
              type="button"
              disabled={embeddingBusy || !draftAi.enabled || !draftAi.embedding_model.trim()}
              onclick={() => void handleBuildVectorsNow()}
              class="border-subtle hover:bg-hover flex shrink-0 items-center gap-1 rounded-md border px-2.5 py-1.5 disabled:opacity-45"
            >
              <Sparkles class="h-3.5 w-3.5" />
              <span>{embeddingBusy ? "索引中..." : "构建向量索引"}</span>
            </button>
          </div>
          {#if embeddingStatus}
            <p class="text-muted text-[11px]">{embeddingStatus}</p>
          {/if}

          <label class="flex cursor-pointer items-center gap-2">
            <input type="checkbox" bind:checked={draftAi.auto_background_organize} />
            <span>后台隐形整理员：空闲保存后自动在后台补齐语义关键词与分类标签</span>
          </label>
        </section>

        <!-- 5. Keyword Extraction Toggles -->
        <section class="border-subtle space-y-2.5 border-t pt-4">
          <h3 class="font-semibold">检索与元数据偏好</h3>
          <label class="flex cursor-pointer items-start gap-2">
            <input type="checkbox" class="mt-0.5" bind:checked={draftKw.local_keyword_extract} />
            <span>
              <strong>本地零配置关键词与离线量化向量（默认开启）</strong>
              <span class="block opacity-65">纯本地微秒级提取关键词与 256 维 int8 向量，支撑混合检索与右侧栏历史关联推荐</span>
            </span>
          </label>
          <label class="flex cursor-pointer items-start gap-2">
            <input type="checkbox" class="mt-0.5" bind:checked={draftKw.ai_auto_keyword_extract} />
            <span>
              <strong>空闲自动调用 AI 增强检索同义词</strong>
              <span class="block opacity-65">配置 BYOK / Ollama 后支持补齐正文中未直接出现的同义概念词</span>
            </span>
          </label>
          <label class="flex cursor-pointer items-start gap-2">
            <input type="checkbox" class="mt-0.5" bind:checked={draftKw.write_keywords_to_frontmatter} />
            <span>
              <strong>将 AI 关键词与标签同步回写至 Markdown Frontmatter</strong>
              <span class="block opacity-65">默认关闭，仅存于本地 SQLite 以保持纯文本干净</span>
            </span>
          </label>
        </section>

        <!-- 6. Local Browser Web Clipper Bridge -->
        <section class="border-subtle space-y-2.5 border-t pt-4">
          <div class="flex items-center justify-between">
            <h3 class="font-semibold">浏览器网页剪藏本地桥接（127.0.0.1）</h3>
            <label class="flex cursor-pointer items-center gap-1.5">
              <input type="checkbox" bind:checked={draftClipper.enabled} />
              <span>启用本地监听</span>
            </label>
          </div>
          <p class="text-muted">
            仅绑定本机回环地址 `127.0.0.1` 并强制校验随机鉴权 Token。可使用仓库 `packages/web-clipper` 浏览器扩展或下方免安装书签脚本一键剪藏网页为纯 Markdown。
          </p>
          <div class="grid grid-cols-2 gap-2">
            <input
              type="number"
              bind:value={draftClipper.port}
              placeholder="端口 (27123)"
              class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
            />
            <input
              type="text"
              bind:value={draftClipper.target_folder}
              placeholder="保存子目录 (如 clips)"
              class="border-subtle rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
            />
          </div>
          <div class="flex flex-wrap items-center gap-1.5">
            <input
              type="text"
              readonly
              value={draftClipper.auth_token}
              class="border-subtle text-muted min-w-0 flex-1 rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
            />
            <button
              type="button"
              onclick={() => void copyClipperToken()}
              class="border-subtle hover:bg-hover flex shrink-0 items-center gap-1 rounded-md border px-2.5 py-1.5"
            >
              <Copy class="h-3.5 w-3.5" />
              <span>复制 Token</span>
            </button>
            <button
              type="button"
              onclick={() => void copyClipperBookmarklet()}
              class="border-subtle hover:bg-hover flex shrink-0 items-center gap-1 rounded-md border px-2.5 py-1.5"
            >
              <Copy class="h-3.5 w-3.5" />
              <span>复制剪藏书签脚本</span>
            </button>
          </div>
        </section>
      </div>

      <div class="mt-5 flex items-center justify-between gap-2">
        <span class="text-muted truncate text-xs">{feedback}</span>
        <div class="flex shrink-0 gap-2">
          <button
            type="button"
            onclick={() => {
              deviceFlowPolling = false;
              open = false;
              onclose();
            }}
            class="border-subtle hover:bg-hover rounded-md border px-3 py-1.5 text-xs"
          >
            取消
          </button>
          <button
            type="button"
            disabled={saving}
            onclick={() => void handleSave()}
            class="bg-accent rounded-md px-3 py-1.5 text-xs font-medium text-white disabled:opacity-50"
          >
            {saving ? "保存中..." : "保存配置"}
          </button>
        </div>
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
