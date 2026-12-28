import { scopeFromQuery, titleFromHash } from "../components/changes/changesWindow";
import { mountPage } from "../mountPage";
import { ChangesWindowApp } from "./ChangesWindowApp";

const title = titleFromHash(location.hash);
if (title) document.title = title;
mountPage(<ChangesWindowApp scope={scopeFromQuery(location.search)} title={title} />);
