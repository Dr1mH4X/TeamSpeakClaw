"use strict";
Object.defineProperty(exports, "__esModule", { value: true });
exports.default = Home;
var react_1 = require("react");
var clsx_1 = require("clsx");
var Link_1 = require("@docusaurus/Link");
var Layout_1 = require("@theme/Layout");
var Heading_1 = require("@theme/Heading");
var index_module_css_1 = require("./index.module.css");
var Translate_1 = require("@docusaurus/Translate");
function HomepageHeader() {
    return (<header className={index_module_css_1.default.heroBanner}>
      <div className="container" style={{ position: "relative", zIndex: 1 }}>
        <Heading_1.default as="h1" className={index_module_css_1.default.hero__title}>
          TeamSpeakClaw
        </Heading_1.default>
        <p className={index_module_css_1.default.hero__subtitle}>
          <Translate_1.default id="homepage.tagline">下一代 TeamSpeak LLM 集成</Translate_1.default>
        </p>
        <div className={index_module_css_1.default.buttons}>
          <Link_1.default className={(0, clsx_1.default)("button button--lg", index_module_css_1.default.getStartedButton)} to="/docs/setup">
            <Translate_1.default id="homepage.getStarted">快速开始</Translate_1.default>
          </Link_1.default>
        </div>
      </div>
    </header>);
}
function Home() {
    return (<Layout_1.default title={(0, Translate_1.translate)({ id: "homepage.title", message: "首页" })} description={(0, Translate_1.translate)({
            id: "homepage.description",
            message: "TeamSpeak Agent",
        })}>
      <HomepageHeader />
      <main className={index_module_css_1.default.featuresSection}>
        <div className="container">
          <div className="row">
            <FeatureItem title={<Translate_1.default id="homepage.features.naturalInteraction.title">
                  自然交互
                </Translate_1.default>} description={<Translate_1.default id="homepage.features.naturalInteraction.description">
                  使用自然语言控制您的服务器。无需记忆指令。
                </Translate_1.default>}/>
            <FeatureItem title={<Translate_1.default id="homepage.features.rbacSecurity.title">
                  RBAC 安全机制
                </Translate_1.default>} description={<Translate_1.default id="homepage.features.rbacSecurity.description">
                  基于角色的访问控制系统。安全、细粒度且强大。
                </Translate_1.default>}/>
            <FeatureItem title={<Translate_1.default id="homepage.features.skillSystem.title">
                  丰富的技能系统
                </Translate_1.default>} description={<Translate_1.default id="homepage.features.skillSystem.description">
                  内置音乐控制、即时重放、联网搜索等技能。
                </Translate_1.default>}/>
            <FeatureItem title={<Translate_1.default id="homepage.features.lightweight.title">
                  极致轻量
                </Translate_1.default>} description={<Translate_1.default id="homepage.features.lightweight.description">
                  Docker 运行内存占用低至 6MB，同类项目通常占用 100MB+
                </Translate_1.default>}/>
          </div>
        </div>
      </main>
    </Layout_1.default>);
}
function FeatureItem(_a) {
    var title = _a.title, description = _a.description;
    return (<div className="col col--3">
      <div className={index_module_css_1.default.featureCard}>
        <Heading_1.default as="h3" className={index_module_css_1.default.featureCardTitle}>
          {title}
        </Heading_1.default>
        <p className={index_module_css_1.default.featureCardDesc}>{description}</p>
      </div>
    </div>);
}
