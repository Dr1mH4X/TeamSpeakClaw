import React from "react";
import clsx from "clsx";
import Link from "@docusaurus/Link";
import Layout from "@theme/Layout";
import Heading from "@theme/Heading";
import styles from "./index.module.css";
import Translate, { translate } from "@docusaurus/Translate";

type FeatureItemProps = {
  title: React.ReactNode;
  description: React.ReactNode;
};

function HomepageHeader() {
  return (
    <header className={styles.heroBanner}>
      <div className="container" style={{ position: "relative", zIndex: 1 }}>
        <Heading as="h1" className={styles.hero__title}>
          TeamSpeakClaw
        </Heading>
        <p className={styles.hero__subtitle}>
          <Translate id="homepage.tagline">下一代 TeamSpeak LLM 集成</Translate>
        </p>
        <div className={styles.buttons}>
          <Link
            className={clsx("button button--lg", styles.getStartedButton)}
            to="/docs/setup"
          >
            <Translate id="homepage.getStarted">快速开始</Translate>
          </Link>
          <Link
            className={clsx("button button--lg", styles.secondaryButton)}
            to="/config"
          >
            <Translate id="homepage.configBuilder">配置生成器</Translate>
          </Link>
        </div>
      </div>
    </header>
  );
}

export default function Home(): React.JSX.Element {
  return (
    <Layout
      title={translate({ id: "homepage.title", message: "首页" })}
      description={translate({
        id: "homepage.description",
        message: "TeamSpeak Agent",
      })}
    >
      <HomepageHeader />
      <main className={styles.featuresSection}>
        <div className="container">
          <div className="row">
            <FeatureItem
              title={
                <Translate id="homepage.features.naturalInteraction.title">
                  自然交互
                </Translate>
              }
              description={
                <Translate id="homepage.features.naturalInteraction.description">
                  使用自然语言控制您的服务器。无需记忆指令。
                </Translate>
              }
            />
            <FeatureItem
              title={
                <Translate id="homepage.features.rbacSecurity.title">
                  RBAC 安全机制
                </Translate>
              }
              description={
                <Translate id="homepage.features.rbacSecurity.description">
                  基于角色的访问控制系统。安全、细粒度且强大。
                </Translate>
              }
            />
            <FeatureItem
              title={
                <Translate id="homepage.features.skillSystem.title">
                  丰富的技能系统
                </Translate>
              }
              description={
                <Translate id="homepage.features.skillSystem.description">
                  内置音乐控制、即时重放、联网搜索等技能。
                </Translate>
              }
            />
            <FeatureItem
              title={
                <Translate id="homepage.features.lightweight.title">
                  极致轻量
                </Translate>
              }
              description={
                <Translate id="homepage.features.lightweight.description">
                  Docker 运行内存占用低至 6&nbsp;MB，同类项目通常占用 100&nbsp;MB+。
                </Translate>
              }
            />
          </div>
        </div>
      </main>
    </Layout>
  );
}

function FeatureItem({ title, description }: FeatureItemProps) {
  return (
    <div className="col col--3">
      <div className={styles.featureCard}>
        <Heading as="h3" className={styles.featureCardTitle}>
          {title}
        </Heading>
        <p className={styles.featureCardDesc}>{description}</p>
      </div>
    </div>
  );
}
