import { db } from 'atom-file-icons';
import 'atom-file-icons/dist/index.css';

// The icon database is the file-icons/atom data set (MIT), shipped as a plain
// JS port so it needs no Atom runtime. `db.matchName` resolves a file name to
// its icon, `db.matchLanguage` resolves a language/alias to its icon — both
// return an icon whose `getClass(0)` yields "<icon-class> <light-colour>".
function getClassByLanguage(lang: string): string | null {
    const icon = db.matchLanguage(lang);

    return icon ? icon.getClass(0) : null;
}

function getClassByName(name: string): string | null {
    const icon = db.matchName(name);

    return icon ? icon.getClass(0) : null;
}

export { getClassByLanguage, getClassByName };
export default { getClassByLanguage, getClassByName };
