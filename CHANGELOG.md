# Changelog

All notable changes to **Oczi** are recorded here.

## 0.5.28 — unreleased

**Free search keeps answering when DuckDuckGo throttles, and a failed lookup no longer ends in a request for a key.**

- The search client now sends browser headers, so DuckDuckGo and Brave stop turning it away at once; when one engine blocks, the question moves on: DuckDuckGo, its lite page, Brave, Bing, and last Wikipedia's search API — keyless, with the asking words like "co oznacza" or "what is" stripped before the query.
- When no engine answers, the assistant says briefly that it could not check, and still gives a plain definition from its own knowledge, marked as not verified.
- The assistant no longer points at Settings or at pasting a key: keyless search is the default, and Tavily and Brave stay an option for those who have their own key.

## 0.5.27 — 2026-12-18

**The cleaning tab explains itself: what each row removes, what it leaves alone, and which folders it would delete.**

- Every row has a **What it removes** toggle with a plain-words answer: what gets deleted, and what stays. The browser row says it plainly in the row itself — HTTP cache only, no cookies, logins, passwords or history — and the app/launcher row says no settings, saves or accounts.
- Folders left by uninstalled apps and old installers in Downloads are listed by name with each folder's size, biggest first, in a readable list under the row instead of a comma-separated note.
- A warning under that list says the folders may hold game saves or settings, to check them before cleaning, and that they are deleted for good.
- The folder rows carry no clipped text: the notes wrap inside the panel, and each row now shows its own toggle in place of a longer line.

## 0.5.26 — 2026-12-18

**The cleaning tab reaches the rest of what Windows leaves behind, and browser caches join the safe button.**

- Browser caches are HTTP cache only, so they no longer stand apart: **Clean everything** clears them with the rest. A tick beside each category lets **Clean selected** clear only the ticked ones, with one administrator prompt either way, and still without touching cookies, logins or site storage.
- A quiet line under the buttons says what the tab promises: only junk and leftovers. A second line spells out what each button takes, unticked rows included.
- New rows for crash dumps and error reports, the system's own leftovers (system temp, Delivery Optimization, kernel dumps, the error reports in ProgramData) and the old driver packages, all under the same one administrator prompt.
- Every row has a tick: **Clean everything** clears every row on the tab, the two unticked folder rows included, while **Clean selected** clears only the ticked ones. Everything is deleted for good.
- The folder rows for uninstalled apps and old installers in Downloads start unticked as a warning and are only taken by **Clean selected** when ticked; **Clean everything** always clears them too.
- The folder check compares against uninstall entries, Store packages and the install folders, skips system folders and anything with a current file inside, so a folder that is still in use is never offered.
- Epic Games Launcher's web cache is picked up with the other launcher caches.

## 0.5.25 — 2026-12-18

**The cleaning tab finds what the old sweep missed, and says why anything stayed.**

- The sweep now names the caches apps and launchers rebuild: Discord, Slack, Teams, Spotify, VS Code, Steam's in-app browser and the Chromium inside the game launchers, plus the browser HTTP caches behind their own careful button.
- Browser caches mean the `Cache` and `Code Cache` folders only. Cookies, logins and site storage are never named, and a path guard refuses anything that is not a cache folder.
- Folders only an administrator may empty are now part of the same prompt: NVIDIA's `UpdateFramework` and `Downloader` copies, `C:\NVIDIA` and the older driver package used to be left out of "clear everything", which is why gigabytes stayed behind after a sweep that reported success.
- Files go one at a time instead of folder by folder: one file a program holds open no longer takes its whole folder with it, and its bytes come back as held open rather than dropped.
- The temp folder keeps files written in the last day, `Windows.old` is left to Windows' own Disk Cleanup, and a quote in a path can no longer end the administrator script it sits in.
- The report after a sweep gives the freed and the left-over bytes with the reason, and the rows are measured again right after.

## 0.5.24 — 2026-12-08

**Search keeps answering when a free engine throttles, and DeepSeek's thinking mode stops failing the turn.**

- DuckDuckGo's two no-JS pages share one rate limit, so a single 202 cooled both; an engine on cooldown is now tried once more at the end of the chain instead of leaving it with nobody to ask, one engine is bounded to 7 s and the whole chain to 16 s.
- Bing builds its answer from the first word for a client that is not a browser — "project zomboid build 42" came back as Microsoft Project — so it is asked again with the distinctive word in front, and its snippets are read from the caption under the heading that the old block cut truncated at the "read more" link.
- Results are scored on the first four letters of a word, so a question in an inflected language meets a title that uses another form of the same word, instead of every result looking off-topic.
- A host that answers 403 is dropped rather than asked twice, and its links stop coming back for a while; the fextralife mirror leads for Project Zomboid.
- DeepSeek's thinking mode needs its own trace back on every assistant message and answered 400 without it; the trace now travels with the answer and with the tool calls, and a history written before this rule is stripped and sent again.

## 0.5.23 — 2026-12-01

**Zwykłe zdania znów odpowiadają bez wyszukiwania — do sieci idą tylko pytania i zdania z nazwą.**

- Wyszukiwanie przed odpowiedzią rusza, gdy w zdaniu jest znak zapytania, słowo pytające, wzmianka o wersji albo nazwa w formie, w jakiej naprawdę występuje: skrót (GTA, PZ), człon z liczbą (Windows 11) albo dwa wyrazy z wielkiej litery (Project Zomboid).
- „Dzięki, to wszystko na dziś" i „dobra, a co dalej z tym" nie ruszają sieci, więc odpowiadają od razu zamiast czekać na wyniki.
- Pytania o własny komputer (śmieci, dysk, procesy, pamięć, temperatura) idą do narzędzi lokalnych, a nie do wyszukiwarki, która tego nie widzi.

## 0.5.22 — 2026-11-29

**Wyszukiwanie jest podstawą odpowiedzi: wyniki niosą treść strony, źródła są oceniane tak samo w każdym trybie, a gdy nic nie da się sprawdzić, odpowiedź mówi to wprost i podaje, co zmienić.**

- Wynik wyszukiwania zawiera teraz treść strony, nie sam nagłówek, więc odpowiedź stoi na tym, co źródło naprawdę mówi. Stronę pobiera dostawca wyników, więc blokada 403 po stronie serwisu nie przeszkadza.
- Wyniki bez związku z pytaniem są odrzucane, strony z gotowymi odpowiedziami odsiewane, a źródła oficjalne i społecznościowe idą pierwsze — w każdym trybie: Tavily, Brave i darmowych silnikach.
- Gdy wyniki to same nagłówki, model ma przed odpowiedzią przeczytać stronę i przyznać się do tego, czego nie przeczytał.
- Strona, która raz odmówiła (403), jest omijana przez pół godziny, żeby tura nie traciła rund na to samo.
- Gdy żadne źródło nie odpowiedziało, pod odpowiedzią pojawia się zdanie, że wyszukiwarki nie odpowiadają, i wskazówka: Brave albo Tavily w Ustawieniach plus klucz.
- Zdanie z nazwą własną jest sprawdzane w sieci nawet bez znaku zapytania, a polecenia akcji odpowiadają od razu. Model porównuje datę z promptu z tym, co pamięta, zanim napisze, że czegoś jeszcze nie ma.
- Klucz do Brave albo Tavily znów da się zapisać; nieudany zapis pokazuje powód, zamiast zostawiać żółtą kropkę.
- Odmowy stron i błędy wyszukiwania trafiają do logu.

## 0.5.21 — 2026-11-28

**Pytanie idzie najpierw do wyszukiwarki, więc odpowiedź o grze, programie czy wersji stoi na tym, co model przeczytał, a nie na pamięci.**

- Pierwsza runda takiego pytania to wymuszone `web_search`: „jak", „czy", „co się zmieniło w wersji 42" nie kończą się już odpowiedzią z danych sprzed dwóch lat.
- Prośba o zrobienie czegoś, na przykład otwarcie programu albo ustawienie przypomnienia, wyszukiwarki nie rusza i odpowiada tak szybko jak wcześniej.

## 0.5.20 — 2026-11-28

**Odpowiedzi DeepSeeka trzymają się bliżej tego, co da się sprawdzić, a myślenie nie zjada już końca odpowiedzi.**

- Tura bez myślenia prosi model o mniejszą losowość (0,3 zamiast domyślnej 1,0), więc rzadziej dorzuca szczegół, którego nie ma z czego potwierdzić.
- Z włączonym myśleniem odpowiedź ma 32 tys. tokenów zamiast 8 tys. Wcześniej rozumowanie zabierało miejsce na samą odpowiedź i ucinało ją w połowie.

## 0.5.19 — 2026-11-28

**Przypomnienia czekają na Twoje „Jasne", a prawy klik nie otwiera już menu przeglądarki.**

- Przypomnienie stoi na karcie, dopóki nie klikniesz **Jasne** albo **+10 min**. Klik poza wyspą
  i Esc go nie zamykają — wcześniej karta zsuwała się po pierwszym kliknięciu, a po pół godziny ta
  sama karta mówiła „Przegapione przypomnienie", choć cały czas była na ekranie. Przegapione jest
  teraz tylko to, co wypadło, gdy Oczi nie działał.
- W grze albo innej aplikacji pełnoekranowej przypomnienie też się pokazuje, a na karcie odlicza się
  5 sekund. Po nich klik w grę odkłada kartę i zamyka przypomnienie tak samo jak **Jasne**, więc nie
  wraca jako przegapione; wcześniej nie dało się go zamknąć bez trafienia w przycisk.
- Karta, której nikt nie potwierdził, nie blokuje kolejnych: po minucie ustępuje nowemu
  przypomnieniu, a sama wraca do kolejki.
- Prawy klik w Oczi nie otwiera menu przeglądarki z **Drukuj** i **Odśwież**.
- W Sprzątaniu zniknął nagłówek „Dwie góry do wywiezienia" wraz z opisem pod nim, a przy czyszczeniu
  aktualizacji zostało samo zdanie o zgodzie administratora.

## 0.5.18 — 2026-11-23

**Ustawienia nie gubią klucza, gdy okno jest w trakcie przebudowy.**

- Zapis klucza API i ustawień ponawia żądanie, gdy Tauri odpowie „failed to acquire
  webview reference" — wcześniej ten komunikat trafiał do karty jako czerwony błąd, a klucz nie
  był zapisywany wcale.
- Ten sam komunikat sprawiał, że karta pokazywała brak klucza, choć wpis był w Menedżerze
  poświadczeń; po ponowieniu odczyt wraca i przycisk nie kłamie.

## 0.5.17 — 2026-11-22

**Oceny Steam w pigułce Gry i karta aktualizacji, która czeka na Twoją decyzję.**

- Gry pokazują pod cenami to, co gracze sądzą o grze: werdykt Steam w rodzaju „Bardzo pozytywne"
  oraz liczbę ocen pozytywnych i negatywnych. Liczby są z tej samej strony sklepu, którą otwiera
  przycisk Steam, więc nie kłócą się z tym, co tam widać, a gdy Steam nie odpowie, karta pokazuje
  tylko ceny.
- Karta z nową wersją nie znika sama. Czeka, aż klikniesz **Wiem, dzięki** albo **Zrestartuj teraz**;
  restart zamyka Oczi, instaluje pobrany plik i wraca już jako nowa wersja. Klik poza wyspą ani Esc
  jej nie zamykają, a przy kolejnym otwarciu wyspy wraca na wierzch, dopóki nie zdecydujesz.
- Wyspa zamyka się i chowa domyślnie po 5 sekundach, a w Ustawieniach jest przełącznik **Górna
  krawędź**: wyłączony zostawia wywoływanie tylko skrótem, więc machanie myszką u góry przestaje
  otwierać Oczi.
- Tekst w czacie daje się zaznaczyć myszką. Powitanie trwa sekundę i macha łapką, a domyślne skróty
  to **Alt+R** dla wyspy, **Ctrl+Shift+S** dla zrzutu i **Ctrl+Shift+P** dla przypięcia.
- Raport obserwacji przewija się do końca. Wcześniej wiersze kurczyły się, żeby zmieścić się
  w karcie, a reszta zostawała ucięta bez paska. Mniej w nim też powtórzeń: jeden proces nazwany
  raz zamiast pod każdym zatrzymaniem, dwie ostatnie linie sieci zamiast pięciu, a rytm zacięć
  w tej samej linii co ich liczba.
- Zakończona obserwacja otwiera raport na pełnej karcie, a nie w zwiniętym pasku, który zaraz się
  chował — wcześniej wyglądało to tak, jakby przycisk nic nie robił.
- Health czyta dziennik zdarzeń z ostatniej doby zamiast trzech: szare wpisy sprzed dni przestały
  spychać w dół to, co wydarzyło się dzisiaj.
- DeepSeek ma jedną wersję modelu, Flash: większy nic nie wniósł do karty tej wielkości.
- Gemini odpowiada szybciej. Model, który przed chwilą odmówił albo nie odpowiedział w porę, nie
  jest pytany ponownie w każdej rundzie, a przerwa między próbami nie dokłada się do zmiany modelu.
  Rozmowa wysyła ostatnie kilka wymian zamiast całej historii, a przy Gemini nie ma przełącznika
  myślenia, bo o poziomie decyduje model. Model, który w ogóle nie odpowiada (a tak robi Gemini,
  gdy jego limit jest wyczerpany, a w zapytaniu są narzędzia), jest traktowany jak zajęty i wędrówka
  idzie dalej, zamiast powtarzać go trzy razy. Tura ma też własny limit: po 95 sekundach karta mówi,
  że padło połączenie, zamiast czekać do końca swojego limitu i milczeć. Domyślnym modelem Gemini jest
  `gemini-3.5-flash-lite`, a zapasowym `gemini-3.1-flash-lite`: darmowy plan daje im 500 zapytań
  dziennie, podczas gdy model bez „lite" kończy się po dwudziestu.

## 0.5.16 — 2026-11-21

**Menu pod prawym przyciskiem wraca do stanu, w którym działa, a aktualizacja ma pasek.**

- Przełącznik zapisuje oba wpisy w profilu, których potrzebują różne buildy Windows 11 — także ten
  drugi, który czyta nowe menu po aktualizacji z listopada 2026 — a wpis w profilu zapisuje sama
  aplikacja, bez pytania o uprawnienia. Zgoda administratora dotyczy tylko blokady systemowej.
- Poprzednia wersja zlecała wpis w profilu PowerShellowi, który odmawiał zapisu pustej nazwy
  wartości — i przełącznik zostawiał komputer bez żadnego z mechanizmów.
- Gdy pobiera się nowa wersja, na wyspie jest karta z paskiem i procentem; po sprawdzeniu pliku
  mówi, że aktualizacja zainstaluje się po zamknięciu Oczi.

## 0.5.15 — 2026-11-21

**Klasyczne menu działa też na Windows 11 24H2 i nowszych.**

- Przełącznik ustawia oba mechanizmy naraz: wpis w swoim profilu, który czytają starsze buildy, i
  blokadę nowego menu w rejestrze systemowym, którą czytają 24H2 i nowsze. Ta druga część wymaga
  jednej zgody administratora, a okno pokazuje przycisk, gdy jej brakuje.
- Przycisk nie udaje sukcesu, gdy zapisała się tylko połowa ustawienia — dopóki blokada systemowa
  nie jest zapisana, wiersz mówi, że potrzebne są uprawnienia.

## 0.5.14 — 2026-11-21

**Klasyczne menu, odświeżanie w Debloat i okno, które daje się rozciągnąć.**

- W Dodatkach jest przełącznik klasycznego menu pod prawym przyciskiem, ustawiony tak jak na Twoim
  komputerze; po zmianie restart Eksploratora jest jednym kliknięciem obok.
- Zrzut ekranu i upuszczony plik mają w czacie × — obraz znika razem z plikiem, zanim poleci z pytaniem.
- Autostart i Dodatki mają małe odświeżanie, więc program usunięty poza Oczim znika z listy bez
  zamykania okna.
- Okno daje się rozciągnąć za prawy dolny róg; rozmiar jest tymczasowy i wraca do normy po schowaniu.
- gg.deals: klucz z wklejonym znakiem niedrukowalnym jest czyszczony, a odmowa API pokazuje swoje
  zdanie („Invalid key.") zamiast samego HTTP 400.

## 0.5.13 — 2026-11-18

**Karta PC otwiera się od razu, a czyszczenie mówi, co robi.**

- Wszystkie odczyty karty PC (pakiety, gry, przełączniki, autostart, kosz, pozostałości) idą naraz
  i każde pokazuje się, gdy tylko dotrze — zamiast czekać w kolejce, przez co okno wyglądało na martwe.
- Zamiast „…" jest napisane, co się dzieje, więc pierwsze wejście w Debloat nie wygląda na zawieszone.
- Przy „Wyczyść wszystko" okno mówi, że Windows zapyta raz o zgodę administratora i że potem czyści
  się samo. Niebieskie okno PowerShell już się nie pokazuje — skrypt chodzi ukryty.
- Autostart pokazuje też zadania systemowe startujące przy logowaniu (Hermes, GHelper, AMD, Google
  i podobne), których wcześniej brakowało względem Menedżera zadań. Przełącznik wyłącza samo zadanie,
  a zadania, których nie da się przełączyć bez administratora, nie są w ogóle pokazywane.
- Autostart nie pokazuje już składników samego Windows (Security Health i reszta z folderu Windows) —
  nikt ich nie wyłączy przez pomyłkę. Przy znanych nazwach jest jedna linia, co to jest.

## 0.5.12 — 2026-11-18

**Oczi aktualizuje się sama, a w spoczynku oddaje kartę graficzną.**

- Nowa wersja pobiera się w tle, jest sprawdzana sumą sha256 z GitHuba i instaluje się po cichu
  po zamknięciu Oczi — bez instalatora do klikania i bez UAC, bo instaluje się per-user.
  Karta „nowa wersja" mówi teraz, że Oczi zrobi to sama.
- Tag wydania (`windows-v0.5.10`) jest wreszcie czytany jako wersja. Wcześniej sprawdzanie
  aktualizacji nie widziało żadnego nowego wydania.
- Zwinięta wyspa po minucie bezruchu zatrzymuje rysowanie: postać zamiera, a karta graficzna
  schodzi do zera. Wraca natychmiast na kursor, akord lub kartę.
- Naprawione: zwinięty pasek rysował pełną prędkością (60 fps) zamiast 15, bo jego widok to `prompt`.
- Okno zrzutu ekranu zwalniane dwie minuty po zrzucie — wcześniej trzymało własny renderer
  (ok. 47 MB) do końca sesji.
- Liczby komputera i stan odtwarzacza odświeżają się rzadko, gdy wyspa jest złożona (30 s i 12 s),
  i wracają do 5 s i 2 s, gdy na nie patrzysz.
- Uruchamianie przy starcie jest pilnowane przy każdym uruchomieniu: aktualizacja nie zostawia już
  przełącznika zaznaczonego, ale bez wpisu w Windows.

## 0.5.10 — 2026-11-17

**Debloat sprząta także to, co po instalatorach i buildach zostaje na dysku.**

- Nowe wiersze w Debloat: `Package Cache` (instalatory trzymane do naprawy), sieroce pakiety
  w `C:\Windows\Installer` i cache narzędzi (cargo, npm, uv). Każdy ma własny rozmiar i własny przycisk,
  a `Wyczyść wszystko` bierze wszystkie naraz pod jedną zgodą administratora.
- Sierocy pakiet to ten, którego nie nazywa już żaden zarejestrowany produkt: Oczi czyta to z rejestru
  i pokazuje rozmiar bez pytania o zgodę, usuwa dopiero po niej, a wszystko zapisane w ostatnim
  tygodniu pomija.
- Wiersz poprzedniego sterownika NVIDIA obejmuje teraz też pakiety, które NVIDIA App pobiera
  i rozpakowuje przy każdej aktualizacji sterownika.
- Shader cache'y i zrzuty awarii zostają nietknięte — odbudowują się albo są potrzebne do diagnozy.

## 0.5.9 — 2026-11-16

**Darmowe Gemini wytrzymuje więcej niż jedno zadanie, a Game Bar znika tylko tak, jak należy.**

- Gemini ma teraz trzy modele zamiast jednego i Oczi sam przechodzi na następny, gdy jeden zużyje
  swój dzienny limit. Darmowy klucz liczy limit osobno dla każdego modelu, więc 20 zapytań na dobę
  przestaje kończyć dzień po pierwszym zadaniu z terminalem czy wyszukiwaniem.
- Dopiero gdy wyczerpią się wszystkie modele, karta mówi ile darmowy plan daje, o której limit się
  resetuje i na którego providera przełączyć.
- Xbox Game Bar zniknął z listy paczek do wyczyszczenia. Usunięcie go stamtąd zdejmowało nakładkę,
  ale zostawiało włączone nagrywanie w tle i jego wpisy w rejestrze. Teraz usuwa go wyłącznie karta
  Game Bar w pigułce: najpierw wyłącza nagrywanie, potem zabiera pakiet, a na końcu sprawdza, co
  Windows naprawdę usunął.
- Skan zdrowia czyta teraz także sam zrzut pamięci: gdy po blue screenie Windows zapisał plik, Oczi
  otwiera go debuggerem Microsoftu i podaje nazwę bugchecka, moduł i symbol, w którym wyjątek wybuchł,
  oraz górę stosu. Debugger doinstalowuje sam, zrzut kopiuje jedną zgodą administratora, a raport kończy
  wersją BIOS-u i najnowszymi sterownikami.
- Naprawione cztery testy zdrowia, które nie kompilowały się od poprzedniego wydania.
- Okna, których nikt nie używa — ustawienia, zdrowie, sprzątanie i wybór obszaru zrzutu — nie wiszą
  już w tle: powstają przy pierwszym otwarciu i znikają po zamknięciu. Przy bezczynności to cztery
  procesy mniej i kilkadziesiąt megabajtów.

## 0.5.8 — 2026-11-13

**Sprzątanie ma wreszcie co sprzątać: pozostałości po aktualizacjach.**

- W zakładce Sprzątanie, pod folderem tymczasowym i Koszem, doszły dwie osobne pozycje: poprzedni
  sterownik NVIDIA i resztki po aktualizacjach Windows. Mają własne przyciski, więc „Opróżnij oba"
  nigdy ich nie zabiera.
- Poprzedni sterownik to pakiet, który w magazynie sterowników zostaje po aktualizacji (u mnie 2,9 GB);
  usuwany przez `pnputil`, czyli z jedną zgodą administratora i bez możliwości cofnięcia sterownika.
- Resztki po aktualizacjach Windows to pobrane aktualizacje, katalog `$WinREAgent`, `Windows.old`
  i foldery etapowe po aktualizacji funkcji — razem kilka GB, które normalnie znikają dopiero przy
  „Oczyszczaniu dysku".
- Cache shaderów NVIDIA (`DXCache`) zostaje nietknięty: odbudowuje się podczas gry, więc nie jest
  pozostałością i pilnuje tego test.
- Przypinki nie budzą już dwunastu ukrytych okien przy starcie: okno powstaje wtedy, gdy przypinka
  naprawdę jest na ekranie, więc bez przypinek Oczi trzyma kilkaset MB pamięci mniej.
- Skan zdrowia czyta teraz to, co Windows zapisał o ostatnim nagłym zgaśnięciu: czy był blue screen,
  czy powstał zrzut, czy sprzęt zgłosił błąd i co zmieniło się w minutach przed. Karta mówi jednym
  zdaniem, co się stało, a w czacie odpowiada na to samo pytanie szczegółowo.
- Usługi, które nie wstały przy starcie, i pojedyncze crashe programów zniknęły z listy. Program
  pojawia się tam od trzeciej awarii, bo jedna zamknięta gra nie jest usterką komputera.
- Wpisy starsze niż doba przestają psuć ocenę: zostają w raporcie jako `past`, więc karta sama wraca
  do 100%, gdy nic nowego się nie dzieje.

## 0.5.7 — 2026-11-12

**Szukanie w sieci nie kończy się już po dwóch pytaniach.**

- Wyszukiwarka nie poddaje się, gdy DuckDuckGo zacznie blokować: Oczi próbuje dalej przez Bing
  i Brave, a silnika, który odmówił, nie męczy przez kilka minut.
- Dyktowanie zniknęło z aplikacji razem z instalatorem, który woził model mowy — zostaje jeden,
  lekki instalator.

## 0.5.6 — 2026-11-06

**Dwanaście przypinek naraz, i żadna nie znika sama.**

- Przypinka nie znika sama: wisi, dopóki jej nie zamkniesz, i po restarcie Oczi wraca tam, gdzie ją
  zostawiłeś — razem z rysunkiem i przygaszeniem.
- Gdy wszystkie dwanaście są zajęte, nowy kadr nie jest przyjmowany: na zaznaczeniu pojawia się
  zdanie, że trzeba najpierw którąś zamknąć, a to, co już wisi, zostaje nietknięte.
- Raport z obserwacji zacięć pokazuje trzy najdłuższe postoje z programem, który je trzymał.

## 0.5.5 — 2026-11-01

**The watch now looks at the internet too, and Debloat stops offering what Windows will not change.**

- Observing a freeze also pings the internet and the router every two seconds: the card shows lost
  pings, the round-trip time and every dropout, and ends with which side failed — the router, the
  provider, or the Wi-Fi.
- A deep health scan tests the line for its whole minute without getting longer, and the report
  carries the numbers: median, loss, and how many pings it took.
- Debloat hides settings this account cannot write at all, instead of showing a switch that fails on
  every press.
- The PC tiles carry an icon and a colour each — heart for Health, bin for Debloat, timer for the
  watch — and the watch buttons use the same one.
- The screenshot shortcut works again after a pin was started and cancelled, and the pin no longer
  makes the next screenshot a pin.

## 0.5.4 — 2026-10-28

**Silent over a fullscreen app.**

- While another app runs fullscreen on the display the island lives on, the top edge belongs to
  that app: the wake band is off and hovering the top of the screen no longer pulls Oczi out.
- The island folds away when that app takes the screen, and the shortcut still opens it in the
  middle of anything — after which it is used exactly as usual.
- A fullscreen app on a *different* display changes nothing, and the cursor poll drops to its
  slowest rate for as long as the game runs.
- Settings → General has the switch for it: **Tryb gry**, on by default, with a line saying what it
  does.

## 0.5.3 — 2026-10-24

**Debloat became a small toolbox**: packages, Windows settings, autostart and cleaning, one tab each.

- **Tweaks**: thirteen Windows settings with a switch each — classic right-click menu, widgets, Copilot,
  web results in Start, Explorer suggestions, telemetry — every change recorded, with **Cofnij** and
  **Przywróć domyślne**, and an Explorer restart when a setting needs one.
- **Autostart**: what Windows starts at logon, switched exactly the way Task Manager switches it.
- **Cleanup**: measures the temp folder and the Recycle Bin, empties both and reports what the
  measurement says was freed, with files in use left alone and counted.
- **Game Bar and DVR are one button**: uninstalling also switches background recording off, installing
  switches it back on.
## 0.5.2 — 2026-10-22

**Gemini beside DeepSeek — and the Gemini key is free.**

- Settings → DeepSeek / Gemini switches the provider: **Gemini (free)**, with a key of your own from Google AI
  Studio — no card, no billing, enough quota for everyday questions — or DeepSeek, which is paid
  per use.
- Everything behaves the same on either one: the tools, screenshots, dropped files and the answer
  format. The key stays in the Windows Credential Manager and only ever reaches the provider you
  picked.

## 0.5.1 — 2026-10-22

**A pinned screenshot**: a region that stays on the screen instead of becoming a question.

- Press `Ctrl+Alt+Shift+P`, drag out a region, and it stays exactly where you left it — above
  everything, across monitors, and over a game running in a window.
- Draw on it with the pen or write on it with the text tool, in five colours; a caption takes its
  size from the arrow keys, wraps inside the picture and can be dragged where it belongs.
- Right-click it for the menu: ask about it, copy the text inside it, copy the picture, save it,
  fade it, or close every pin at once. The wheel resizes it, Shift with the wheel fades it.
- The pin beside the × turns it into an ordinary window, and up to four can hang side by side.
- The shortcut is set in Settings → General, beside the others.

## 0.5.0 — 2026-10-21

**The PC pill became a toolbox** instead of a page of numbers.

- **Health** checks the machine on demand: the load right now, three days of the event log, autostart
  leftovers, disks, a waiting restart. It answers with a score and a list where every line says what
  it means.
- **Deeper** reads a week of crash reports, names the module that took a program down, explains what
  the bugcheck code is about, and asks the model for a plan — a paragraph above the list, not a
  separate window.
- **Debloat** lists what Windows brought with it, split into safe and careful, and removes only the
  packages you tick.
- **A freeze watch**: fifteen or thirty minutes of sampling once a second, writing down every moment
  the machine stopped, with the process — or the driver time — behind it. It ends by itself and
  nothing keeps running.
- Empty autostart entries can be switched off the way Task Manager does it, so they can be switched
  back on.

## 0.4.2 — 2026-10-19

- New Games pill: type a title and get its price — the cheapest key right now next
  to what Steam charges, and each one's record low.
- Prices come from the gg.deals API with your own key, which you generate in your
  gg.deals settings; the region field sets the currency, so Poland gets złoty.
- The cover and the title lookup come from Steam, and the card opens the gg.deals
  page for the game, where every shop offer is listed.

## 0.4.1 — 2026-10-19

- Reminders and routines can repeat monthly now, on the same day of the month and
  at the same clock time.
- A day a month does not have falls back to its last one, so something set for the
  31st comes back on the 30th in April and on the 28th in February, instead of
  skipping a month.
- Asking for it in words works as well as the word itself: a repeat in Polish or
  English that means once a month is understood.

## 0.4.0 — 2026-10-13

**Oczi became smarter.** It now does things later by itself, and plays what you
ask for instead of handing you a list to pick from.

### Routines

- Oczi keeps working when you are not looking. Tell it what should happen and
  when — open a game in a quarter of an hour, put music on, close everything in
  the evening — and it works the steps out for itself from what it already knows
  how to do: opening a program or a page, playing something, running a command,
  closing a process. If something is beyond it, it says so instead of scheduling
  a promise.
- A routine can repeat every day, on working days, or weekly — or every so many
  minutes, for something that should come back more often than once a day, and
  reminders take those intervals too. Asking in a new conversation lists what is
  set, and if Oczi was closed when one came due, it says so rather than
  pretending it ran.
- Each run leaves a small card with a tick that folds away by itself: green when
  every step went through, amber when one did not, naming the step that failed.

### YouTube

- YouTube plays instead of searching.

### Fixes

- The opening greeting no longer holds the island on screen after it has
  finished, so the card about a new version is shown rather than waiting behind
  it.

## 0.3.0 — 2026-10-10

- Dictation, in the installer whose name says voice: press its shortcut, speak, and
  the sentence goes to the chat by itself. The speech is turned into text on this
  computer, so it needs no key and no extra service.
- Oczi listens again once it has answered, so a conversation can be held by voice:
  speak, read the answer, speak again. The microphone becomes a red circle while it
  is recording, and an amber one while the words are being written.
- The dictation shortcut and the language it listens for are in the settings next to
  the other shortcuts. The ordinary installer shows them too, and says that the
  engine is not in that one.
- The model and the libraries the engine needs travel inside the voice installer,
  which is why that one is a few hundred megabytes instead of two.
- The terminal tool no longer waits for a program it started, so opening a browser
  answers instead of leaving the answer stuck.
- A frame that throws takes nothing with it: the island keeps drawing instead of
  freezing on the last thing it painted.
- Clicking elsewhere closes the island while an answer is being written, and a turn
  that never comes back gives up after two minutes rather than leaving the dots
  running.

## 0.2.0 — 2026-10-08

- Oczi sets reminders itself now: ask for one in the chat and a card comes up at
  the right moment, with **OK** and **+10 min**. Nothing is installed for it and
  nothing is written outside `%APPDATA%\Oczi`: no scripts, no scheduled tasks.
- A reminder can repeat: every day, on working days, or once a week at the same
  time. The card says which.
- A reminder that came due while Oczi was closed is shown as **missed**, and it
  offers no **+10 min**. Ten more minutes of a day that has gone makes no sense. One
  left unanswered for half an hour turns into **missed** where it stands, even when
  it came up while Oczi was running.
- A reminder that was never answered comes back on the next launch, so a card lost
  to a shutdown or a restart is not lost with it. Asking what is planned in a new
  conversation lists the same reminders.
- Clicking somewhere else hides a reminder card without dismissing it: it is still
  there the next time the island is opened, and only **OK** or **+10 min** end it.
  The first three seconds ignore that click, so one already on its way when the card
  appears cannot take it away.
- An empty chat shows what Oczi can do, one line at a time: set a reminder, ask
  about a page, snip the screen, ask what is planned today, or turn the terminal on
  and hand it work on your computer.
- The model is told to set reminders rather than build them out of scripts, and it
  is told to set a repeating one when that is what was asked for.
- Oczi knows which processes in Task Manager are its own: its windows are drawn by
  Edge WebView2, so the `msedgewebview2.exe` processes running under Oczi belong to
  Oczi — closing one closes its window.
- A question about autostart is answered from a real read of the machine: the Run
  keys for the user and the machine, the Startup folders, and the services set to
  start on their own, each with the Task Manager switch and whether the program is
  still on the disk. An entry an uninstalled program left behind is called a leftover
  instead of being listed as something that loads at logon. `oczi.exe --startup`
  prints that same read.

## 0.1.7 — 2026-10-06

- You can pick both keyboard shortcuts yourself now: in Settings → General, click
  the field and press the combination you like, one for the island and one for the
  screenshot. A key on its own is turned down, because Oczi would then take it
  everywhere on the desktop.
- New pill **PC**: processor, memory, disk space and battery, read on your own
  machine. No key, no account, and it says nothing about a battery if you have none.
  Under the bars it lists the three processes holding the most memory, added up per
  executable name so a browser with a dozen helpers reads as one row. Windows' own
  plumbing — the shell and its hosts, the services, Defender, the update machinery —
  and the WebView2 helpers stay out of that list: nobody can act on them, and what
  is left is what a person can actually close.
- New pill **Music**: whatever Windows says is playing, so Spotify, a browser tab
  and VLC all work. No login, no key. Track, artist, a progress bar, play/pause and
  skipping.
- While music is playing, its pill becomes the active one: the island opens on the
  player and the chat field waits underneath.
- Clicking the island opens the home screen. The summon shortcut still opens the
  chat, with the cursor in the field.
- A fresh install starts with **PC** and **Music** switched on, the two that need no
  key and no account. Every service that asks for one stays off until it is picked.
- The compact bar shows every service that is switched on.
- A new track no longer makes the island peek: the player updates quietly, and the
  island still opens on the player when it is clicked.
- A card no longer counts down to close while the cursor is on the island.
- A long track title no longer widens the player until the service column beside it
  is clipped: the player's rows shrink and ellipsise instead.
- The countdown buttons inside the island save only the two numbers they change,
  instead of writing the whole settings file back. A page holding an older copy can
  no longer put its own values over the chords you recorded.
- "New chat" is a labelled button, instead of a plus that looked like adding a file.

## 0.1.6 — 2026-10-06

- The card that appears after an update carries the notes for this build. 0.1.5
  shipped without them, so updating to it passed in silence; nothing else changed.

## 0.1.5 — 2026-10-06

- Answers read as prose again. A bullet's text was laid out inside a row of columns:
  every bold word, every fragment of a sentence became its own column, so one line
  came out scattered across the card, with words flung to the edge and sentences cut
  in half. The text of a list item is one block now, long paths wrap inside the card
  instead of widening it, and rows sit a little closer.
- Markdown the model sends anyway is folded into the few shapes the card shows well:
  a table becomes one line per row, a heading a bold line, a fenced block a small
  monospace panel, and rules and quotes are dropped.
- Answers are shorter: two to four lines, with more only when the question asks for
  steps or detail, and no preamble, repetition or closing offer of help.
- The model finally sees its own replies. They were missing from the conversation,
  so it read a stack of its own unanswered questions and answered several at once,
  repeated what it had already said, or took an older question for the current one.

## 0.1.4 — 2026-10-04

- **Settings → General → Island lives on** now lists every display, numbered the way Windows
  numbers it, so the island can be pinned to one specific monitor instead of only
  the main one or the one under the cursor. The pick is stored under the display's
  device name, which outlives a restart; a monitor that is unplugged later falls
  back to the main one, and the picker says so instead of silently moving the
  island somewhere else. The list is re-read every time the settings window is
  opened, so a display plugged in after launch still shows up.
- After an update the island says what changed: a short card with the notable
  changes for the version that just started, shown once, and only after the
  greeting has had its turn. A fresh install is not offered one — there is nothing
  to catch up on.
- That same card reports a newer release. It costs one anonymous call to the GitHub
  API per launch, waits at most six seconds for it, and says nothing at all when
  there is no connection or no release to compare against. It is the only request
  the app makes on its own, and it does not repeat while Oczi sits in the
  background.

## 0.1.3 — 2026-10-04

- Coming back after a long idle no longer shows her as a giant square, or as nothing
  at all: the first frame could arrive carrying the clock of the last frame before the
  sleep, and the step it produced ran the day backwards. The frame loop now keeps its
  own clock, so the little Oczis beside the pills keep their shape too.

## 0.1.2 — 2026-10-03

First release under its own name. Oczi is a Windows fork of Coucou: the code is
MIT, the name, the character and the icon are not (see LICENSE-ASSETS.md).

**The character**

- Oczi replaces the original mascot: a crystal drawn from data — a parametric
  hull, a palette, two eyes and three shards orbiting her — in `src/bot/skin.ts`,
  with the engine reading that description instead of hard-coded shapes. The app
  icon is generated from the same geometry by `npm run icons`, so the two cannot
  drift apart.

**The chat**

- The chat looks things up instead of answering from memory: the model gets a web
  search tool and a page reader, and sources come back in the answer. Settings →
  Internet has an off switch and the backend choice (keyless DuckDuckGo by
  default, Brave or Tavily with a key). Today's date goes into the prompt so the
  model stops guessing the year.
- The chat has hands. Settings → Terminal is off by default and warns before it
  turns on; once on, `run_terminal` runs a command and waits for it, `launch_app`
  opens a program or a file by name, and `terminal_job` / `terminal_output` /
  `terminal_kill` handle long work in the background. Every command is logged,
  commands are killed when they overrun, and nothing of ours outlives the app.
- Runs against the DeepSeek API (with a Thinking switch) instead of the Claude API.
- Added the "eye": a region screenshot pinned to the next question.

**The app**

- English by default, Polish one setting away. `npm run check:i18n` keeps the two
  tables in step and fails the build when Polish text is left in a UI file, and
  switching the language re-loads the island so every view is re-translated. The
  remembered choice is applied before the first view is built — the island builds
  its home view while the boot reply is still on its way, so without that the home
  page came up English on every start.
- File drag-and-drop onto the island goes through the app's own drop target, so
  files land reliably on Windows.
- Survives a crash inside WebView2: the reason and exit code go to the log and
  Oczi restarts itself instead of showing the runtime's error page. Three
  restarts in ten minutes and it gives up, saying so in the tray tooltip.
- Lighter when nobody is looking: the frame loop stops while the island is tucked
  away (~1 % of a core), runs at 30 fps for an open card nobody is touching, 15 fps
  for the small bar, and at full rate the moment the cursor is on the island or
  the chat is in use.
- Coming back from the top edge, the bar arrives before the character in it:
  Oczi overhangs her bar by design, and used to be on screen while it was still a
  sliver.
- The drop card's two buttons work: the sequence's card is painted on a canvas, and
  the invisible card of ordinary views used to lie on top of it and swallow the
  click — *Ask about it* only worked where the two happened to line up, and *Cancel*
  never did.
- How long the small bar waits before it hides is a setting of its own, next to the
  one for the big card, instead of a fixed sixty seconds.
- The island can be dragged along the top of the screen: press and hold her body
  (not a control) and she follows, and where she is left is remembered as a
  fraction of the room she has, so it survives a restart and another resolution.
- A link in an answer is a link: the chat is plain text, so addresses were just grey
  words you could not click. They are found in the text, underlined in the accent
  colour, and open in your own browser.
- An answer can carry a little structure: **bold** for key words, `code` for commands
  and paths, and plain bullet or numbered lists. The model is told to keep it short
  and to use nothing else — no headings, no tables, the card is too small for them.
- Oczi stays inside the card while it changes shape. She is drawn outside the
  card's clip on purpose — she overhangs the bar — so while a card grew or shrank
  she hung off its corner; the silhouette holds everything in until it settles.
- The big light-blue square that flashed past the window edge is gone: it was Oczi
  travelling from the bar to her place in the card, with her glow lighting up before
  the card had finished growing.
- No more flash of a big stretched square when she wakes: the sizes and places the
  frame loop caches are dropped the moment the island goes to sleep, so the first
  frame back re-asserts them instead of painting what the DOM still carried.

- Reading a page no longer takes the app down. Two places cut the page text by
  byte count instead of by character, so a page with an accent in the wrong spot
  panicked — and a release build aborts on a panic. A panic now also writes its
  own line to the log, with the file and line number.

**Removed**

- The macOS/Swift front end and every Linux/macOS build step: the repo is
  Windows-only now.
- The Claude Code integration (session ticker, permission approval, hook relay)
  entirely.
