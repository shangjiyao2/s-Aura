import React, { useEffect, useMemo, useState } from "react";
import ReactDOM from "react-dom/client";
import { Button, Checkbox, ConfigProvider, Select, Space, Typography } from "antd";
import { useTranslation } from "react-i18next";
import "@/i18n";
import i18n, { detectSystemLang } from "@/i18n";
import {
  finishOnboarding,
  listDesktopItems,
  loadRules,
  loadSettings,
} from "@/ipc";
import type { DesktopItem, Rule, Settings } from "@/ipc/types";
import { DEFAULT_SETTINGS } from "@/stores/settingsStore";
import { matchRule, resolveFenceTitle } from "@/rules/engine";

const { Title, Paragraph, Text } = Typography;

/** 首次运行三步引导（T5-3，UI 规范 3.1）。 */
function OnboardingApp() {
  const { t } = useTranslation();
  const [step, setStep] = useState(0);
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [rules, setRules] = useState<Rule[]>([]);
  const [items, setItems] = useState<DesktopItem[]>([]);

  useEffect(() => {
    loadSettings().then((s) => {
      setSettings(s);
      i18n.changeLanguage(s.language === "system" ? detectSystemLang() : s.language);
    });
    loadRules().then(setRules);
    listDesktopItems().then(setItems);
  }, []);

  /** 每条规则命中的桌面项数量（预览用） */
  const counts = useMemo(() => {
    const map = new Map<string, number>();
    for (const it of items) {
      const r = matchRule(it, rules);
      if (r) map.set(r.id, (map.get(r.id) ?? 0) + 1);
    }
    return map;
  }, [items, rules]);

  const changeLang = (v: Settings["language"]) => {
    setSettings((s) => ({ ...s, language: v }));
    i18n.changeLanguage(v === "system" ? detectSystemLang() : v);
  };

  const finish = (withRules: boolean) => {
    finishOnboarding(
      { ...settings, onboarded: true },
      withRules ? rules : null,
      withRules,
    ).catch(() => undefined);
  };

  const steps = [
    // Step 0 欢迎
    <Space direction="vertical" size="large" style={{ width: "100%" }} key="0">
      <Title level={3}>{t("onboarding.welcomeTitle")}</Title>
      <Paragraph type="secondary">{t("onboarding.welcomeDesc")}</Paragraph>
      <div>
        <Text style={{ marginRight: 12 }}>{t("settings.language")}</Text>
        <Select
          style={{ width: 180 }}
          value={settings.language}
          onChange={changeLang}
          options={[
            { value: "system", label: t("settings.followSystem") },
            { value: "zh-CN", label: "简体中文" },
            { value: "en-US", label: "English" },
          ]}
        />
      </div>
      <Space>
        <Button type="primary" size="large" onClick={() => setStep(1)}>
          {t("onboarding.start")}
        </Button>
        <Button size="large" onClick={() => finish(false)}>
          {t("onboarding.skip")}
        </Button>
      </Space>
    </Space>,

    // Step 1 自动整理预览
    <Space direction="vertical" size="middle" style={{ width: "100%" }} key="1">
      <Title level={3}>{t("onboarding.previewTitle")}</Title>
      <Paragraph type="secondary">{t("onboarding.previewDesc")}</Paragraph>
      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
        {rules.map((r) => (
          <Checkbox
            key={r.id}
            checked={r.enabled}
            onChange={(e) =>
              setRules((rs) =>
                rs.map((x) =>
                  x.id === r.id ? { ...x, enabled: e.target.checked } : x,
                ),
              )
            }
          >
            {resolveFenceTitle(r.targetFence)}（{counts.get(r.id) ?? 0}）
          </Checkbox>
        ))}
      </div>
      <Space>
        <Button type="primary" size="large" onClick={() => setStep(2)}>
          {t("onboarding.apply")}
        </Button>
        <Button size="large" onClick={() => finish(false)}>
          {t("onboarding.skip")}
        </Button>
      </Space>
    </Space>,

    // Step 2 完成
    <Space direction="vertical" size="middle" style={{ width: "100%" }} key="2">
      <Title level={3}>{t("onboarding.doneTitle")}</Title>
      <ul style={{ color: "rgba(0,0,0,0.55)", lineHeight: 2, paddingLeft: 20 }}>
        <li>{t("onboarding.tip1")}</li>
        <li>{t("onboarding.tip2")}</li>
        <li>{t("onboarding.tip3")}</li>
      </ul>
      <Checkbox
        checked={settings.autostart}
        onChange={(e) =>
          setSettings((s) => ({ ...s, autostart: e.target.checked }))
        }
      >
        {t("onboarding.enableAutostart")}
      </Checkbox>
      <Button type="primary" size="large" onClick={() => finish(true)}>
        {t("onboarding.finish")}
      </Button>
    </Space>,
  ];

  return (
    <ConfigProvider>
      <div style={{ padding: "28px 36px", height: "100vh", overflow: "auto" }}>
        {steps[step]}
      </div>
    </ConfigProvider>
  );
}

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <OnboardingApp />
  </React.StrictMode>,
);
