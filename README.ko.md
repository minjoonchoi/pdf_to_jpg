# pdf_to_jpg (한국어)

PDFium 기반의 고품질 렌더링으로 PDF의 각 페이지를 JPEG 이미지로 변환하는 Rust CLI/GUI입니다. 바이너리 옆에 PDFium 네이티브 라이브러리를 동봉하는 스크립트와, PATH 설정을 도와주는 선택적 설치 옵션을 제공합니다.

## 주요 기능
- 전체 페이지 또는 특정 페이지만 변환 (GUI 썸네일 선택 or CLI `--pages`)
- DPI(`--dpi`)와 JPEG 품질(`--quality`) 제어
- 파일명 접두사(`--prefix`) 지정, 기본값은 입력 파일명 + `_`
- `--out`을 생략하면 입력 파일과 동일 경로에 `<입력파일명>/` 디렉토리 생성 후 저장
- 스크립트가 OS/ARCH에 맞는 PDFium을 자동으로 받아 동봉
- 원할 경우 `~/.zshrc` PATH를 추가하는 설치 옵션 제공(옵트인)

## GUI (인자 없이 실행)
- 인자 없이 실행하면 데스크탑 UI로 시작합니다.
- 헤더(상단 고정):
  - 좌측: [PDF 아이콘] Choose PDF…, [폴더 아이콘] Choose Output…
  - 우측: 파일 선택 시 빨간 Clear(✕) 아이콘과 파일명 표시(아이콘+텍스트 전체 영역 클릭으로 해제)
- 썸네일: 한 줄 가로 스크롤; 클릭으로 선택/해제 토글; Select All / Deselect All 제공
- 푸터(하단 고정):
  - 우측: [Extract 아이콘] Extract 버튼
- 선택된 페이지가 없을 때 Extract를 누르면 알럿을 띄우고 작업을 취소합니다.
- 변환 완료 시 결과 디렉토리를 파일 관리자에서 자동으로 엽니다.
- 드래그앤드롭은 제거되어 더 컴팩트한 레이아웃을 제공합니다.
- 창: 가로 620px; 썸네일 유무에 따라 창 높이를 자동으로 타이트하게 조정
- 스타일: 헤더/푸터는 추가 패딩과 테두리를 제거했고, 모든 컨트롤(아이콘+텍스트 버튼)의 높이를 28px로 통일했습니다. 선택 컨트롤 위 여백도 최소화했습니다.

## CLI 사용법
```bash
# 모든 페이지 변환, 출력 경로 기본(입력 파일 옆 디렉터리)
pdf_to_jpg /path/to/doc.pdf

# 특정 페이지 변환, 출력 디렉터리 지정
pdf_to_jpg /path/to/doc.pdf --pages 1,3,5-7 --out ./out

# DPI/품질 제어
pdf_to_jpg /path/to/doc.pdf --dpi 200 --quality 90

# 파일명 접두사 지정
pdf_to_jpg /path/to/doc.pdf --prefix thumb_
```

결과 파일명 규칙: `<prefix><4자리 페이지번호>.jpg`

## 빌드 및 동봉
```bash
# 저장소 루트에서 실행
./scripts/build
# target/<profile>/ 아래에 실행 파일과 네이티브 라이브러리가 나란히 생성됩니다.
```

## 설치(선택)
```bash
./scripts/build --install
# ~/.local/bin 에 실행 파일과 라이브러리를 복사하고, ~/.zshrc 에 PATH 블록을 추가합니다.
source ~/.zshrc
```

제거:
```bash
./scripts/build --uninstall
```

## PDFium 탐색 순서
실행 시 아래 순서로 PDFium을 찾습니다.
1. 실행 파일과 같은 디렉터리(동봉된 라이브러리)
2. 환경변수 `PDFIUM_LIB_PATH` (라이브러리 전체 경로)
3. 시스템 라이브러리 경로(플랫폼 기본 이름)

## 참고 사항
- macOS에서 다운로드된 라이브러리가 검역(Quarantine)될 수 있습니다. 필요 시:
  `xattr -d com.apple.quarantine libpdfium.dylib`
- 크로스 컴파일 시 스크립트 실행 전 `TARGET` 환경변수를 설정하세요.
