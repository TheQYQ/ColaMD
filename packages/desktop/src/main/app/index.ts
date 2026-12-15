import path from 'path'
import fsPromises from 'fs/promises'
import { exec } from 'child_process'
import dayjs from 'dayjs'
import log from 'electron-log'
import { app, BrowserWindow, clipboard, dialog, nativeTheme, shell, ipcMain } from 'electron'
import type { BrowserWindowConstructorOptions } from 'electron'
import { isChildOfDirectory } from 'common/filesystem/paths'
import { addAllowedRoot, assertPathInScope } from '../security/pathScope'
import type { IUserPreferences } from '@shared/types/preferences'
import { isLinux, isOsx, isWindows } from '../config'
import parseArgs from '../cli/parser'
import { normalizeAndResolvePath } from '../filesystem'
import { normalizeMarkdownPath } from '../filesystem/markdown'
import { registerKeyboardListeners } from '../keyboard'
import { selectTheme } from '../menu/actions/theme'
import { dockMenu } from '../menu/templates'
import registerSpellcheckerListeners from '../spellchecker'
import { watchers } from '../utils/imagePathAutoComplement'
import { onInternalChannel } from '../utils/internalIpc'
import { resolveStartupPlan } from '../utils/startupPlan'
import { WindowType } from '../windows/base'
import EditorWindow from '../windows/editor'
import SettingWindow from '../windows/setting'
import { setLanguage } from '../i18n'
import { getNativeThemeSource, isDarkApplicationTheme } from './nativeTheme'
import type Accessor from './accessor'
import type WindowManager from './windowManager'
import { typedHandle } from '../ipc/typedHandle'
import { typedOn } from '../ipc/typedOn'
import { typedSend } from '../ipc/typedSend'

interface CliArgs {
  _: string[]
  [flag: string]: unknown
}

interface PathInfo {
  isDir: boolean
  path: string
}

// A11Y-11 (R1): Chromium builds its accessibility tree lazily and only when its
// screen-reader heuristic fires; that heuristic depends on the platform and the
// launching shell, so the tree can silently not exist — which is why this used
// to be forced on unconditionally. Forcing it costs every keystroke 10-45x on
// large documents (browser-process AX updates scale with the document; measured
// in docs/PERF_HANDOFF.md §10.2/§11), so the default now follows the heuristic
// and the `alwaysEnableAccessibility` preference restores the old guarantee for
// users who need it. e2e forces the tree on via COLAMD_FORCE_ACCESSIBILITY so
// the AX specs still test a real one (see test/e2e/helpers.ts).
const enableAccessibilityIfRequested = (alwaysEnableAccessibility: boolean): void => {
  if (process.env.COLAMD_FORCE_ACCESSIBILITY === '1' || alwaysEnableAccessibility) {
    app.setAccessibilitySupportEnabled(true)
  }
}

class App {
  private _accessor: Accessor
  private _args: CliArgs
  private _openFilesCache: PathInfo[]
  private _openFilesTimer: ReturnType<typeof setTimeout> | null
  private _windowManager: WindowManager
  private _themeListenerRegistered: boolean

  /**
   * @param accessor The application accessor for application instances.
   * @param args Parsed application arguments.
   */
  constructor(accessor: Accessor, args: Partial<CliArgs>) {
    this._accessor = accessor
    this._args = (args as CliArgs) || ({ _: [] } as CliArgs)
    this._openFilesCache = []
    this._openFilesTimer = null
    this._windowManager = this._accessor.windowManager
    // this.launchScreenshotWin = null // The window which call the screenshot.
    // this.shortcutCapture = null

    // Initialize main process language
    this._listenForIpcMain()
    // Initialize theme listener
    this._themeListenerRegistered = false
  }

  /**
   * The entry point into the application.
   */
  init(): void {
    // Enable these features to use `backdrop-filter` css rules!
    if (isOsx) {
      app.commandLine.appendSwitch('enable-experimental-web-platform-features', 'true')
    }

    app.on('second-instance', (_event, argv, workingDirectory) => {
      const { _openFilesCache, _windowManager } = this
      const args = parseArgs(argv.slice(1)) as CliArgs

      const buf: PathInfo[] = []
      for (const pathname of args._) {
        // Ignore all unknown flags
        if (pathname.startsWith('--')) {
          continue
        }

        const info = normalizeMarkdownPath(path.resolve(workingDirectory, pathname))
        if (info) {
          buf.push(info as PathInfo)
        }
      }

      if (args['--new-window']) {
        this._openPathList(buf, true)
        return
      }

      _openFilesCache.push(...buf)
      if (_openFilesCache.length) {
        this._openFilesToOpen()
      } else {
        const activeWindow = _windowManager.getActiveWindow()
        if (activeWindow) {
          activeWindow.bringToFront()
        }
      }
    })

    app.on('open-file', this.openFile) // macOS only

    app.on('ready', this.ready)

    app.on('window-all-closed', () => {
      // Close all the image path watcher
      for (const watcher of watchers.values()) {
        watcher.close()
      }
      this._windowManager.closeWatcher()
      if (!isOsx) {
        app.quit()
      }
    })

    app.on('activate', () => {
      // macOS only
      // On OS X it's common to re-create a window in the app when the
      // dock icon is clicked and there are no other windows open.
      if (this._windowManager.windowCount === 0) {
        this.ready()
      }
    })

    // Prevent to load webview and opening links or new windows via HTML/JS.
    app.on('web-contents-created', (_event, contents) => {
      contents.on('will-attach-webview', (event) => {
        event.preventDefault()
      })
      contents.on('will-navigate', (event) => {
        event.preventDefault()
      })
      contents.setWindowOpenHandler(() => {
        return { action: 'deny' }
      })
    })
  }

  /**
   * Initialize main process language from preferences.
   *
   * Must be awaited at the start of `ready()`: `app.getLocale()` returns an
   * empty string on Windows when called before the `ready` event, and the
   * result has to be settled before the first window loads so the renderer
   * starts with the right locale.
   */
  private async _initializeLanguage(): Promise<void> {
    try {
      const preferences = this._accessor.preferences
      let currentLanguage = preferences.getItem<string>('language')

      // First start: auto-detect from the system language. hasPreferencesFile
      // is a constructor-time snapshot, so it still means "no stored settings
      // existed at launch"; the schema default makes getItem useless for this
      // check because it returns 'en' even when nothing was ever saved.
      if (!preferences.hasPreferencesFile) {
        // Packaged builds on Windows report the app UI locale (en-US by
        // default) from getLocale() regardless of the user's actual system
        // language; getSystemLocale() reads the OS language/regional settings
        // and matches it in dev and packaged builds alike.
        const systemLanguage = app.getSystemLocale?.() || app.getLocale()
        log.info(`System language detected: ${systemLanguage} (app locale: ${app.getLocale()})`)

        // Supported language list (based on languages actually supported by the project)
        const supportedLanguages = [
          'en',
          'zh-CN',
          'zh-TW',
          'ja',
          'ko',
          'fr',
          'de',
          'es',
          'nl',
          'pt',
          'ru'
        ]

        // Language mapping: system language code -> application language code
        const languageMap: Record<string, string> = {
          'zh-CN': 'zh-CN',
          'zh-TW': 'zh-TW',
          'zh-HK': 'zh-TW',
          'zh-Hans-CN': 'zh-CN',
          'zh-Hant-TW': 'zh-TW',
          'zh-Hans': 'zh-CN',
          'zh-Hant': 'zh-TW',
          zh: 'zh-CN',
          en: 'en',
          'en-US': 'en',
          'en-GB': 'en',
          ja: 'ja',
          'ja-JP': 'ja',
          ko: 'ko',
          'ko-KR': 'ko',
          fr: 'fr',
          'fr-FR': 'fr',
          de: 'de',
          'de-DE': 'de',
          es: 'es',
          'es-ES': 'es',
          nl: 'nl',
          'nl-NL': 'nl',
          'nl-BE': 'nl',
          pt: 'pt',
          'pt-BR': 'pt',
          ru: 'ru',
          'ru-RU': 'ru'
        }

        // An empty locale (offline environment, unavailable before ready, …)
        // must fall back to 'en' and never hit the map below.
        currentLanguage = systemLanguage ? languageMap[systemLanguage] || 'en' : 'en'

        // If the detected language is not in the supported list, use English
        if (!supportedLanguages.includes(currentLanguage)) {
          currentLanguage = 'en'
        }

        // Save the detected language setting
        this._accessor.preferences.setItem('language', currentLanguage)
        log.info(`Auto-detected and set language to: ${currentLanguage}`)
      }

      setLanguage(currentLanguage)
      log.info(`Main process language initialized to: ${currentLanguage}`)
    } catch (error) {
      log.error('Failed to initialize main process language:', error)
      // If an error occurs, use English as the default language
      setLanguage('en')
    }
  }

  getScreenshotFileName(): string {
    const screenshotFolderPath = this._accessor.dataCenter.getItem('screenshotFolderPath') as string
    const fileName = `${dayjs().format('YYYY-MM-DD-HH-mm-ss')}-screenshot.png`
    return path.join(screenshotFolderPath, fileName)
  }

  ready = async (): Promise<void> => {
    // A11Y-11 (R1): see enableAccessibilityIfRequested above for why this is
    // no longer unconditional.
    enableAccessibilityIfRequested(
      this._accessor.preferences.getItem<boolean>('alwaysEnableAccessibility')
    )

    // Detect/store the language before any window exists so the renderer
    // starts with the right locale on its startup language query.
    await this._initializeLanguage()

    const { _args: args, _openFilesCache } = this
    const { preferences, editorBufferStore, dataCenter } = this._accessor

    // Initialize language settings
    const { startUpAction, defaultDirectoryToOpen, theme, language } = preferences.getAll()
    const followSystemTheme = preferences.getItem<boolean>('followSystemTheme')
    const lastOpenedFolder = preferences.getItem<string>('lastOpenedFolder')
    const lightModeTheme = preferences.getItem<string>('lightModeTheme')
    const darkModeTheme = preferences.getItem<string>('darkModeTheme')

    if (language) {
      setLanguage(language)
    }

    // Grant mutation scope for app-managed locations: the user data dir is
    // always allowed (it is the app's own config/storage area); the configured
    // image folder when set (renderer may write uploaded images there). The
    // folder lives in DataCenter because only its dialog may assign it.
    const imageFolderPath = dataCenter.getItem('imageFolderPath') as string | undefined
    addAllowedRoot(app.getPath('userData'))
    if (imageFolderPath) addAllowedRoot(imageFolderPath)

    if (args._.length) {
      for (const pathname of args._) {
        // Ignore all unknown flags
        if (pathname.startsWith('--')) {
          continue
        }

        const info = normalizeMarkdownPath(pathname)
        if (info) {
          _openFilesCache.push(info as PathInfo)
        }
      }
    }

    // We should NOT restore the previous buffer or open a folder if the user just wants to double click to open a file
    let isRestorePathway = false
    if (_openFilesCache.length === 0) {
      const plan = resolveStartupPlan(startUpAction, { defaultDirectoryToOpen, lastOpenedFolder })
      if (plan.kind === 'restore') {
        // Restore based off the previous buffer
        isRestorePathway = true
      } else if (plan.kind === 'open') {
        const info = normalizeMarkdownPath(plan.path)
        if (info) {
          _openFilesCache.unshift(info as PathInfo)
        }
      }
    }

    nativeTheme.themeSource = getNativeThemeSource({ followSystemTheme, theme })

    // Apply theme at startup if "Follow system theme" is enabled
    const isDarkTheme = isDarkApplicationTheme(theme)
    const systemIsDark = nativeTheme.shouldUseDarkColors

    if (followSystemTheme && isDarkTheme !== systemIsDark) {
      const newTheme = systemIsDark ? darkModeTheme : lightModeTheme
      log.info(
        `Following system theme at startup: ${newTheme} (system ${systemIsDark ? 'dark' : 'light'})`
      )
      selectTheme(newTheme)
    }

    onInternalChannel('broadcast-preferences-changed', (change: Partial<IUserPreferences>) => {
      const nextPreferences = {
        ...preferences.getAll(),
        ...change
      }
      nativeTheme.themeSource = getNativeThemeSource(nextPreferences)

      // R1: flipping the switch on takes effect immediately (Electron's API
      // honours a runtime enable); turning it back off does NOT — once enabled
      // the flag cannot be cleared until restart, which is why the settings
      // row carries a "requires restart" note for the off direction.
      if (change.alwaysEnableAccessibility === true) {
        app.setAccessibilitySupportEnabled(true)
      }

      // When followSystemTheme is enabled, immediately switch to match system
      if (change.followSystemTheme === true) {
        const systemIsDark = nativeTheme.shouldUseDarkColors
        const lightModeTheme = preferences.getItem<string>('lightModeTheme')
        const darkModeTheme = preferences.getItem<string>('darkModeTheme')
        const newTheme = systemIsDark ? darkModeTheme : lightModeTheme

        log.info(
          `followSystemTheme enabled, switching to: ${newTheme} (system ${systemIsDark ? 'dark' : 'light'})`
        )
        selectTheme(newTheme)
        preferences.setItem('theme', newTheme)
      }
      // When light/dark mode theme preferences change, apply immediately if following system
      if (
        preferences.getItem<boolean>('followSystemTheme') &&
        (change.lightModeTheme || change.darkModeTheme)
      ) {
        const systemIsDark = nativeTheme.shouldUseDarkColors

        // Get current values, but prefer the NEW values from the change event
        let lightModeTheme = preferences.getItem<string>('lightModeTheme')
        let darkModeTheme = preferences.getItem<string>('darkModeTheme')

        // If these preferences were just changed, use the new values from the change object
        if (change.lightModeTheme !== undefined) {
          lightModeTheme = change.lightModeTheme
        }
        if (change.darkModeTheme !== undefined) {
          darkModeTheme = change.darkModeTheme
        }

        const newTheme = systemIsDark ? darkModeTheme : lightModeTheme

        log.info(`Theme preference changed, applying: ${newTheme}`)
        selectTheme(newTheme)
        preferences.setItem('theme', newTheme)
      }
    })

    // The image folder is stored by DataCenter (only its dialog assigns it) and
    // it doubles as a write-scope root, so the grant follows this broadcast.
    onInternalChannel('broadcast-user-data-changed', (userData: Record<string, unknown>) => {
      const folder = userData.imageFolderPath
      if (typeof folder === 'string' && folder) addAllowedRoot(folder)
    })

    // Listen for system theme changes and auto-switch if enabled
    if (!this._themeListenerRegistered) {
      nativeTheme.on('updated', () => {
        const followSystemTheme = preferences.getItem<boolean>('followSystemTheme')
        const lightModeTheme = preferences.getItem<string>('lightModeTheme')
        const darkModeTheme = preferences.getItem<string>('darkModeTheme')

        if (followSystemTheme) {
          const systemIsDark = nativeTheme.shouldUseDarkColors
          const newTheme = systemIsDark ? darkModeTheme : lightModeTheme
          const currentTheme = preferences.getItem<string>('theme')

          // Only switch if the theme actually needs to change
          if (newTheme !== currentTheme) {
            log.info(
              `System theme changed, switching to: ${newTheme} (system ${systemIsDark ? 'dark' : 'light'})`
            )
            selectTheme(newTheme)
            preferences.setItem('theme', newTheme)
          }
        }
      })
      this._themeListenerRegistered = true
    }

    if (isOsx) {
      app.dock?.setMenu(dockMenu)
    } else if (isWindows) {
      app.setJumpList([
        {
          type: 'recent'
        },
        {
          type: 'tasks',
          items: [
            {
              type: 'task',
              title: 'New Window',
              description: 'Opens a new window',
              program: process.execPath,
              args: '--new-window',
              iconPath: process.execPath,
              iconIndex: 0
            }
          ]
        }
      ])
    }

    const createWindow = (): void => {
      if (isRestorePathway) {
        // We will restore based off the previous buffer, one window per buffer store file
        const bufferStores = editorBufferStore.getAll()
        const bufferStoreList = Object.values(bufferStores) as Array<{
          id: string
          filePath: string | null
        }>
        if (bufferStoreList.length === 0) {
          this._createEditorWindow()
          return
        }

        bufferStoreList.forEach((bufferStoreInfo) => {
          // Read the buffer store file and pass the content
          this._createEditorWindow(null, [], [], {}, bufferStoreInfo)
        })
      } else if (_openFilesCache.length) {
        // We should wipe the buffer store if not it will keep creating new windows whenever we open files via double click in the file manager
        editorBufferStore.clearBufferStoresWithAllSaved()
        this._openFilesToOpen()
      } else {
        this._createEditorWindow()
      }
    }

    if (isLinux) {
      let windowCreated = false

      const createWindowOnce = (): void => {
        if (windowCreated) return
        windowCreated = true
        createWindow()
      }

      // Wait for theme to settle (Linux-specific issue?)
      nativeTheme.once('updated', createWindowOnce)
      // Fallback timeout in case 'updated' never fires (no theme change)
      setTimeout(createWindowOnce, 150)
    } else {
      // Create immediately on Windows/macOS
      createWindow()
    }

    // this.shortcutCapture = new ShortcutCapture()
    // if (process.env.NODE_ENV === 'development') {
    //   this.shortcutCapture.dirname = path.resolve(path.join(__dirname, '../../../node_modules/shortcut-capture'))
    // }
    // this.shortcutCapture.on('capture', async ({ dataURL }) => {
    //   const { screenshotFileName } = this
    //   const image = nativeImage.createFromDataURL(dataURL)
    //   const bufferImage = image.toPNG()

    //   if (this.launchScreenshotWin) {
    //     this.launchScreenshotWin.webContents.send('mt::screenshot-captured')
    //     this.launchScreenshotWin = null
    //   }

    //   try {
    //     // write screenshot image into screenshot folder.
    //     await fse.writeFile(screenshotFileName, bufferImage)
    //   } catch (err) {
    //     log.error(err)
    //   }
    // })
  }

  openFile = (event: Electron.Event, pathname: string): void => {
    event.preventDefault()
    const info = normalizeMarkdownPath(pathname)
    if (info) {
      this._openFilesCache.push(info as PathInfo)

      if (app.isReady()) {
        // It might come more files
        if (this._openFilesTimer) {
          clearTimeout(this._openFilesTimer)
        }
        this._openFilesTimer = setTimeout(() => {
          this._openFilesTimer = null
          this._openFilesToOpen()
        }, 100)
      }
    }
  }

  // --- private --------------------------------

  /**
   * Creates a new editor window.
   */
  private _createEditorWindow(
    rootDirectory: string | null = null,
    fileList: string[] = [],
    markdownList: string[] = [],
    options: Partial<BrowserWindowConstructorOptions> = {},
    bufferStoreInfo: { id: string; filePath: string | null } | null = null
  ): EditorWindow {
    const editor = new EditorWindow(this._accessor)
    if (rootDirectory) {
      this._accessor.preferences.setItems({ lastOpenedFolder: rootDirectory })
    }
    editor.createWindow(rootDirectory, fileList, markdownList, options, bufferStoreInfo)
    this._windowManager.add(editor)
    if (this._windowManager.windowCount === 1) {
      this._accessor.menu.setActiveWindow(editor.id!)
    }
    return editor
  }

  /**
   * Create a new setting window.
   */
  private _createSettingWindow(category?: string | null): void {
    const setting = new SettingWindow(this._accessor)
    setting.createWindow(category ?? null)
    this._windowManager.add(setting)
    if (this._windowManager.windowCount === 1) {
      this._accessor.menu.setActiveWindow(setting.id!)
    }
  }

  private _openFilesToOpen(): void {
    this._openPathList(this._openFilesCache, false)
  }

  /**
   * Open the path list in the best window(s).
   *
   * @param pathsToOpen The path list to open.
   * @param openFilesInSameWindow Open all files in the same window with
   * the first directory and discard other directories.
   */
  private _openPathList(pathsToOpen: PathInfo[], openFilesInSameWindow: boolean = false): void {
    const { _windowManager } = this
    const openFilesInNewWindow = this._accessor.preferences.getItem<boolean>('openFilesInNewWindow')

    const fileSet = new Set<string>()
    const directorySet = new Set<string>()
    for (const { isDir, path } of pathsToOpen) {
      if (isDir) {
        directorySet.add(path)
      } else {
        fileSet.add(path)
      }
    }

    // Grant mutation scope for paths opened via trusted flows (argv/CLI /
    // file-association / recent files all funnel through here). This is a
    // trusted grant site — see pathScope.ts for the threat model.
    for (const dir of directorySet) addAllowedRoot(dir)
    for (const file of fileSet) addAllowedRoot(path.dirname(file))

    // Filter out directories that are already opened.
    for (const window of _windowManager.windows.values()) {
      if (window.type === WindowType.EDITOR) {
        const { openedRootDirectory } = window as EditorWindow
        if (openedRootDirectory && directorySet.has(openedRootDirectory)) {
          window.bringToFront()
          directorySet.delete(openedRootDirectory)
        }
      }
    }

    const directoriesToOpen: { rootDirectory: string | null; fileList: string[] }[] = Array.from(
      directorySet
    ).map((dir) => ({
      rootDirectory: dir,
      fileList: []
    }))
    const filesToOpen = Array.from(fileSet)

    // Discard all directories except first one and add files.
    if (openFilesInSameWindow) {
      if (directoriesToOpen.length) {
        directoriesToOpen[0].fileList.push(...filesToOpen)
        directoriesToOpen.length = 1
      } else {
        directoriesToOpen.push({ rootDirectory: null, fileList: [...filesToOpen] })
      }
      filesToOpen.length = 0
    }

    // Find the best window(s) to open the files in.
    if (!openFilesInSameWindow && !openFilesInNewWindow) {
      const isFirstWindow = _windowManager.getActiveEditorId() === null

      // Prefer new directories
      for (let i = 0; i < directoriesToOpen.length; ++i) {
        const { fileList, rootDirectory } = directoriesToOpen[i]

        let breakOuterLoop = false
        for (let j = 0; j < filesToOpen.length; ++j) {
          const pathname = filesToOpen[j]
          if (isChildOfDirectory(rootDirectory ?? '', pathname)) {
            if (isFirstWindow) {
              fileList.push(...filesToOpen)
              filesToOpen.length = 0
              breakOuterLoop = true
              break
            }
            fileList.push(pathname)
            filesToOpen.splice(j, 1)
            --j
          }
        }

        if (breakOuterLoop) {
          break
        }
      }

      // Find for the remaining files the best window to open the files in.
      if (isFirstWindow && directoriesToOpen.length && filesToOpen.length) {
        const { fileList } = directoriesToOpen[0]
        fileList.push(...filesToOpen)
        filesToOpen.length = 0
      } else {
        const windowList = _windowManager.findBestWindowToOpenIn(filesToOpen)
        for (const item of windowList) {
          const { windowId, fileList } = item

          // File list is empty when all files are already opened.
          if (fileList.length === 0) {
            continue
          }

          if (windowId !== null) {
            const window = _windowManager.get(windowId) as EditorWindow | undefined
            if (window) {
              window.openTabsFromPaths(fileList)
              window.bringToFront()
              continue
            }
            // else: fallthrough
          }
          this._createEditorWindow(null, fileList)
        }
      }

      // Directores are always opened in a new window if not already opened.
      for (const item of directoriesToOpen) {
        const { rootDirectory, fileList } = item
        this._createEditorWindow(rootDirectory, fileList)
      }
    } else {
      // Open each file and directory in a new window.

      for (const pathname of filesToOpen) {
        this._createEditorWindow(null, [pathname])
      }

      for (const item of directoriesToOpen) {
        const { rootDirectory, fileList } = item
        this._createEditorWindow(rootDirectory, fileList)
      }
    }

    // Empty the file list
    pathsToOpen.length = 0
  }

  private _openSettingsWindow(category?: string | null): void {
    const settingWins = this._windowManager.getWindowsByType(WindowType.SETTINGS)
    if (settingWins.length >= 1) {
      // A setting window is already created
      const browserSettingWindow = settingWins[0].win.browserWindow!
      typedSend(browserSettingWindow.webContents, 'settings::change-tab', category)
      if (isLinux) {
        browserSettingWindow.focus()
      } else {
        browserSettingWindow.moveTop()
      }
      return
    }
    this._createSettingWindow(category)
  }

  private _listenForIpcMain(): void {
    registerKeyboardListeners()
    registerSpellcheckerListeners()

    // Handle language setting requests
    typedOn('mt::get-current-language', (event) => {
      const { language } = this._accessor.preferences.getAll()
      event.reply('mt::current-language', language || 'en')
    })

    typedOn('app-create-editor-window', () => {
      this._createEditorWindow()
    })

    onInternalChannel('screen-capture', async (win: BrowserWindow) => {
      if (isOsx) {
        // Use macOs `screencapture` command line when in macOs system.
        const screenshotFileName = await this.getScreenshotFileName()
        exec('screencapture -i -c', async (err) => {
          if (err) {
            log.error(err)
            return
          }
          // The renderer can no longer paste the clipboard bitmap via the
          // removed `document.execCommand('paste')`, so persist the capture to a
          // PNG and hand the path to the renderer to insert at the cursor.
          let savedPath = ''
          try {
            const image = clipboard.readImage()
            // `screencapture` leaves the clipboard untouched when the user
            // cancels (Esc); skip so we don't insert a stale/empty image.
            if (!image.isEmpty()) {
              const bufferImage = image.toPNG()
              await fsPromises.writeFile(screenshotFileName, bufferImage)
              savedPath = screenshotFileName
            }
          } catch (writeErr) {
            log.error(writeErr)
          }
          typedSend(win.webContents, 'mt::screenshot-captured', savedPath)
        })
      } else {
        // TODO: Do nothing, maybe we'll add screenCapture later on Linux and Windows.
        // if (this.shortcutCapture) {
        //   this.launchScreenshotWin = win
        //   this.shortcutCapture.shortcutCapture()
        // }
      }
    })

    onInternalChannel('app-create-settings-window', (category?: string) => {
      this._openSettingsWindow(category)
    })

    onInternalChannel('app-open-file-by-id', (windowId: number, filePath: string) => {
      // `onInternalChannel` is just ipcMain.on — a compromised renderer can
      // forge it. Trusted callers (dialog / sidebar picker) grant the root
      // right before emitting, so the assert passes for them and only for
      // them; opening a tab discloses the file content to the renderer.
      void assertPathInScope(filePath)
        .then(() => {
          const openFilesInNewWindow =
            this._accessor.preferences.getItem<boolean>('openFilesInNewWindow')
          if (openFilesInNewWindow) {
            this._createEditorWindow(null, [filePath])
          } else {
            const editor = this._windowManager.get(windowId) as EditorWindow | undefined
            if (editor) {
              editor.openTab(filePath, {}, true)
            }
          }
        })
        .catch((err: unknown) => {
          log.warn('Rejected file open outside the allowed path scope:', filePath, err)
        })
    })
    onInternalChannel('app-open-files-by-id', async (windowId: number, fileList: string[]) => {
      // Renderer-forgable (plain ipcMain.on); the scope gate lives in
      // _openFilesBy so this registration stays a thin forwarder.
      await this._openFilesBy(windowId, fileList)
    })

    onInternalChannel('app-open-markdown-by-id', (windowId: number, data: string) => {
      const openFilesInNewWindow =
        this._accessor.preferences.getItem<boolean>('openFilesInNewWindow')
      if (openFilesInNewWindow) {
        this._createEditorWindow(null, [], [data])
      } else {
        const editor = this._windowManager.get(windowId) as EditorWindow | undefined
        if (editor) {
          editor.openUntitledTab(true, data)
        }
      }
    })

    onInternalChannel(
      'app-open-directory-by-id',
      async (windowId: number, pathname: string, openInSameWindow: boolean) => {
        // Renderer-forgable (plain ipcMain.on); the scope gate lives in
        // _openDirectoryBy so this registration stays a thin forwarder.
        await this._openDirectoryBy(windowId, pathname, openInSameWindow)
      }
    )

    // --- renderer -------------------

    typedOn('mt::app-try-quit', () => {
      app.quit()
    })

    typedOn('mt::open-file-by-window-id', (_e, windowId: number, filePath: string) => {
      const resolvedPath = normalizeAndResolvePath(filePath)
      // Opening a tab discloses the file content to the renderer, so this
      // renderer-forgable channel gets the same scope gate as
      // mt::fs::read-file. The one legit caller (quickOpen) only opens hits
      // found inside the already-granted search roots.
      void assertPathInScope(resolvedPath)
        .then(() => {
          const openFilesInNewWindow =
            this._accessor.preferences.getItem<boolean>('openFilesInNewWindow')
          if (openFilesInNewWindow) {
            this._createEditorWindow(null, [resolvedPath])
          } else {
            const editor = this._windowManager.get(windowId) as EditorWindow | undefined
            if (editor) {
              editor.openTab(resolvedPath, {}, true)
            }
          }
        })
        .catch((err: unknown) => {
          log.warn('Rejected file open outside the allowed path scope:', resolvedPath, err)
        })
    })

    typedOn('mt::select-default-directory-to-open', async (e) => {
      const { preferences } = this._accessor
      const { defaultDirectoryToOpen } = preferences.getAll()
      const win = BrowserWindow.fromWebContents(e.sender)
      if (!win) return

      const { filePaths } = await dialog.showOpenDialog(win, {
        defaultPath: defaultDirectoryToOpen,
        properties: ['openDirectory', 'createDirectory']
      })
      if (filePaths && filePaths[0]) {
        preferences.setItems({ defaultDirectoryToOpen: filePaths[0] })
      }
    })

    typedOn('mt::open-setting-window', () => {
      this._openSettingsWindow()
    })

    typedOn('mt::make-screenshot', (e) => {
      const win = BrowserWindow.fromWebContents(e.sender)
      ipcMain.emit('screen-capture', win)
    })

    typedOn('mt::request-keybindings', (e) => {
      const win = BrowserWindow.fromWebContents(e.sender)
      if (!win) return
      const { keybindings } = this._accessor
      // Convert map to object
      typedSend(win.webContents, 'mt::keybindings-response', Object.fromEntries(keybindings.keys))
    })

    typedHandle('mt::keybinding-get-pref-keybindings', () => {
      const { keybindings } = this._accessor
      const defaultKeybindings = keybindings.getDefaultKeybindings()
      const userKeybindings = keybindings.getUserKeybindings()
      return { defaultKeybindings, userKeybindings }
    })

    typedHandle('mt::keybinding-save-user-keybindings', async (_event, userKeybindings) => {
      const { keybindings, menu } = this._accessor
      const editorWindows = this._windowManager
        .getWindowsByType(WindowType.EDITOR)
        .map(({ win }) => win.browserWindow)
        .filter((win): win is BrowserWindow => win != null)
      const saved = await keybindings.setUserKeybindings(userKeybindings, editorWindows)

      menu.updateKeybindings()
      const keybindingMap = Object.fromEntries(keybindings.keys)
      for (const win of editorWindows) {
        typedSend(win.webContents, 'mt::keybindings-response', keybindingMap)
      }

      return saved
    })

    typedHandle('mt::fs-trash-item', async (_event, fullPath: string) => {
      await assertPathInScope(fullPath)
      return shell.trashItem(fullPath)
    })
  }

  /**
   * app-open-files-by-id body (batch C): renderer-forgable, so every path
   * gets the same scope gate as the sibling app-open-file-by-id. Trusted
   * callers grant each dirname before emitting (File > Open dialog in
   * menu/actions/file.ts), so the assert passes for them and only for them.
   * A forged non-array payload is normalized to nothing rather than throwing
   * inside the listener.
   */
  private async _openFilesBy(windowId: number, fileList: string[]): Promise<void> {
    const paths = Array.isArray(fileList) ? fileList : []
    try {
      await Promise.all(paths.map((p) => assertPathInScope(p)))
    } catch (err: unknown) {
      log.warn('Rejected app-open-files-by-id outside the path scope:', paths, err)
      return
    }
    const openFilesInNewWindow = this._accessor.preferences.getItem<boolean>('openFilesInNewWindow')
    if (openFilesInNewWindow) {
      this._createEditorWindow(null, paths)
    } else {
      const editor = this._windowManager.get(windowId) as EditorWindow | undefined
      if (editor) {
        editor.openTabsFromPaths(
          paths
            .map((p) => normalizeMarkdownPath(p))
            .filter((i): i is PathInfo => i !== null && !i.isDir)
            .map((i) => i.path)
        )
      }
    }
  }

  /**
   * app-open-directory-by-id body (batch C): renderer-forgable — opening a
   * folder discloses its tree and content. openFileOrFolder grants the
   * directory right before emitting, so legitimate callers always pass;
   * argv/CLI never routes through this channel (it opens windows directly).
   */
  private async _openDirectoryBy(
    windowId: number,
    pathname: string,
    openInSameWindow: boolean
  ): Promise<void> {
    try {
      await assertPathInScope(pathname)
    } catch (err: unknown) {
      log.warn('Rejected app-open-directory-by-id outside the path scope:', pathname, err)
      return
    }
    const { openFolderInNewWindow } = this._accessor.preferences.getAll()
    if (openInSameWindow || !openFolderInNewWindow) {
      const editor = this._windowManager.get(windowId) as EditorWindow | undefined
      if (editor) {
        editor.openFolder(pathname)
        return
      }
    }
    this._createEditorWindow(pathname)
  }
}

export default App
