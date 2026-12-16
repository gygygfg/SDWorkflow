import React from "react";
import ReactDOM from "react-dom/client";
import { App } from "./app/App";
import "./app/backdrop.css";
import { AppProviders } from "./app/providers";
import "./app/styles.css";

const root = document.getElementById("root");
if (!root) throw new Error("#root not found");

ReactDOM.createRoot(root).render(
	<React.StrictMode>
		<AppProviders>
			<App />
		</AppProviders>
	</React.StrictMode>,
);
