import React, { useEffect, useMemo, useRef, useState } from "react";
import ReactDOM from "react-dom/client";
import { isTauri } from "@tauri-apps/api/core";
import { Button, Checkbox, ConfigProvider, Select, theme as antdTheme } from "antd";
import { useTranslation } from "react-i18next";
import "@/i18n";
import i18n, { detectSystemLang } from "@/i18n";
import { finishOnboarding, listDesktopItems, loadRules, loadSettings } from "@/ipc";
import type { DesktopItem, Rule, Settings } from "@/ipc/types";
import { DEFAULT_SETTINGS } from "@/stores/settingsStore";
import { matchRule, resolveFenceTitle } from "@/rules/engine";
import { applyTheme, isDarkTheme, themeTokens } from "@/theme/presets";
import "./onboarding.css";

const desktopHost = isTauri();

/** 原有三步引导采用共享演示区和固定操作栏；只有完成才提交现有 IPC。 */
function OnboardingApp() {
  const { t } = useTranslation();
  const [step, setStep] = useState(0);
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [rules, setRules] = useState<Rule[]>([]);
  const [items, setItems] = useState<DesktopItem[]>([]);
  const [loaded, setLoaded] = useState(!desktopHost);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [systemDark, setSystemDark] = useState(() => matchMedia("(prefers-color-scheme: dark)").matches);
  const mounted = useRef(true);
  const running = useRef(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const content = useRef<HTMLDivElement>(null);

  useEffect(() => {
    mounted.current = true;
    if (desktopHost) {
      Promise.all([loadSettings(), loadRules(), listDesktopItems()]).then(([next, nextRules, nextItems]) => {
        if (!mounted.current) return;
        setSettings(next);
        setRules(nextRules);
        setItems(nextItems);
        void i18n.changeLanguage(next.language === "system" ? detectSystemLang() : next.language);
        setLoaded(true);
      }).catch((failure) => { if (mounted.current) setError(String(failure)); });
    }
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    const media = matchMedia("(prefers-color-scheme: dark)");
    const sync = () => setSystemDark(media.matches);
    media.addEventListener("change", sync);
    return () => media.removeEventListener("change", sync);
  }, []);
  useEffect(() => { applyTheme(settings, systemDark); }, [settings, systemDark]);
  useEffect(() => {
    content.current?.scrollTo({ top: 0 });
    heading.current?.focus({ preventScroll: true });
  }, [step]);

  const counts = useMemo(() => {
    const map = new Map<string, number>();
    for (const item of items) {
      const rule = matchRule(item, rules);
      if (rule) map.set(rule.id, (map.get(rule.id) ?? 0) + 1);
    }
    return map;
  }, [items, rules]);

  const changeLang = (language: Settings["language"]) => {
    setSettings((previous) => ({ ...previous, language }));
    void i18n.changeLanguage(language === "system" ? detectSystemLang() : language);
  };
  const finish = async (withRules: boolean) => {
    if (!desktopHost || !loaded || running.current) return;
    running.current = true;
    setBusy(true);
    setError(null);
    try {
      await finishOnboarding({ ...settings, onboarded: true }, withRules ? rules : null, withRules);
    } catch (failure) {
      if (mounted.current) setError(t("onboarding.finishFailed") + " " + String(failure));
    } finally {
      running.current = false;
      if (mounted.current) setBusy(false);
    }
  };

  const titles = [t("onboarding.welcomeTitle"), t("onboarding.previewTitle"), t("onboarding.doneTitle")];
  const dark = isDarkTheme(settings, systemDark);
  const palette = themeTokens(settings.themePreset, dark);
  const previewRule = rules.find((rule) => rule.enabled);
  const sceneTitle = step === 1 && previewRule ? resolveFenceTitle(previewRule.targetFence) : t("settings.desktopIconsSection");

  return <ConfigProvider theme={{
    algorithm: dark ? antdTheme.darkAlgorithm : antdTheme.defaultAlgorithm,
    token: { colorPrimary: palette.accentSolid, colorBgContainer: palette.panel, colorText: palette.text, colorTextSecondary: palette.muted, colorBorder: palette.border, borderRadius: 6, fontFamily: '"Segoe UI Variable", "Segoe UI", "Microsoft YaHei UI", sans-serif' },
  }}>
    <div className="onboarding-shell">
      <aside className="onboarding-scene" aria-label={t("settings.displayPreview")}>
        <div className="onboarding-scene-brand"><span aria-hidden="true">✦</span><strong>s-Aura</strong></div>
        <div className={"onboarding-scene-stage step-" + step}>
          {step === 0 && <span className="onboarding-hero-mark" aria-hidden="true">✦</span>}
          {step > 0 && <div className="onboarding-demo-fence">
            <div className="onboarding-demo-title"><strong>{sceneTitle}</strong><span aria-hidden="true">⋯</span></div>
            <div className="onboarding-demo-items">
              {[t("settings.previewDocument"), t("settings.previewFolder")].map((name, index) => <div className="onboarding-demo-file" key={name}>
                <svg aria-hidden="true" viewBox="0 0 32 32" fill="none" stroke="currentColor" strokeWidth="1.5">
                  {index ? <path d="M3 10V7h10l3 4h13v17H3V10Z" /> : <><path d="M7 3h12l7 7v19H7V3Z" /><path d="M19 3v8h7M11 16h11M11 21h8" /></>}
                </svg><span>{name}</span>
              </div>)}
            </div>
            {step === 2 && <div className="onboarding-demo-ready"><span aria-hidden="true">✓</span>{t("onboarding.doneTitle")}</div>}
          </div>}
        </div>
        <p className="onboarding-scene-caption">{step === 0 ? t("onboarding.welcomeDesc") : t("onboarding.sceneHint")}</p>
      </aside>
      <main className="onboarding-main">
        <header className="onboarding-header">
          <Button type="text" disabled={step === 0 || busy} onClick={() => setStep((previous) => previous - 1)} aria-label={t("onboarding.back")}><span aria-hidden="true">←</span> {t("onboarding.back")}</Button>
          <span>{t("onboarding.stepProgress", { current: step + 1, total: 3 })}</span>
        </header>
        <div className="onboarding-content" ref={content}>
          <h1 ref={heading} tabIndex={-1}>{titles[step]}</h1>
          {step === 0 && <>
            <p className="onboarding-body">{t("onboarding.welcomeDesc")}</p>
            <div className="onboarding-setting-row"><label htmlFor="onboarding-language">{t("settings.language")}</label>
              <Select id="onboarding-language" value={settings.language} disabled={!loaded || busy} onChange={changeLang} options={[{ value: "system", label: t("settings.followSystem") }, { value: "zh-CN", label: "简体中文" }, { value: "en-US", label: "English" }]} />
            </div>
          </>}
          {step === 1 && <>
            <p className="onboarding-body">{t("onboarding.previewDesc")}</p>
            <div className="onboarding-rule-choices">
              {rules.map((rule) => <Checkbox className={"onboarding-rule-choice" + (rule.enabled ? " is-selected" : "")} key={rule.id} checked={rule.enabled} disabled={!loaded || busy || !desktopHost} onChange={(event) => setRules((previous) => previous.map((entry) => entry.id === rule.id ? { ...entry, enabled: event.target.checked } : entry))}>
                <span>{resolveFenceTitle(rule.targetFence)}</span><small>{counts.get(rule.id) ?? 0}</small>
              </Checkbox>)}
            </div>
            {rules.length === 0 && <p className="onboarding-empty">{t("onboarding.previewEmpty")}</p>}
          </>}
          {step === 2 && <>
            <ul className="onboarding-tips">{["tip1", "tip2", "tip3"].map((key) => <li key={key}><span aria-hidden="true">✓</span>{t("onboarding." + key)}</li>)}</ul>
            <div className="onboarding-setting-row"><Checkbox checked={settings.autostart} disabled={!loaded || busy || !desktopHost} onChange={(event) => setSettings((previous) => ({ ...previous, autostart: event.target.checked }))}>{t("onboarding.enableAutostart")}</Checkbox></div>
          </>}
          {!loaded && !error && <p role="status">{t("settings.loading")}</p>}
          {!desktopHost && <p className="onboarding-notice" role="status">{t("settings.browserPreview")}</p>}
          {error && <p className="onboarding-error" role="alert">{error}</p>}
        </div>
        <footer className="onboarding-footer">
          <div className="onboarding-step-dots" aria-label={t("onboarding.stepProgress", { current: step + 1, total: 3 })}>{titles.map((title, index) => <span key={title} className={index === step ? "is-current" : index < step ? "is-complete" : ""} aria-current={index === step ? "step" : undefined} />)}</div>
          <div className="onboarding-actions">
            {step < 2 && <Button disabled={!desktopHost || !loaded || busy} onClick={() => void finish(false)}>{t("onboarding.skip")}</Button>}
            <Button type="primary" loading={busy} disabled={!loaded || busy || (step === 2 && !desktopHost)} onClick={() => step < 2 ? setStep(step + 1) : void finish(true)}>{t(step === 0 ? "onboarding.start" : step === 1 ? "onboarding.apply" : "onboarding.finish")}</Button>
          </div>
        </footer>
      </main>
    </div>
  </ConfigProvider>;
}

ReactDOM.createRoot(document.getElementById("root")!).render(<React.StrictMode><OnboardingApp /></React.StrictMode>);
