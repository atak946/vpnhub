import { createApp } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import App from "./App.vue";
import TrayPanel from "./components/TrayPanel.vue";
import "./styles.css";

// Aynı arayüz iki pencerede çalışır: ana pencere ve menü çubuğu paneli
const isPanel = getCurrentWindow().label === "panel";
document.documentElement.dataset.window = isPanel ? "panel" : "main";
createApp(isPanel ? TrayPanel : App).mount("#app");
