#include <QtWidgets>

#include <algorithm>
#include <iostream>
#include <ranges>

#include "./ui_mainwindow.h"

#include "aboutdialog.hpp"
#include "inputimage.hpp"
#include "mainwindow.hpp"
#include "pixmapadapter.hpp"

constexpr int PALLETE_VIEW_ITEM_HEIGHT = 40;

MainWindow::MainWindow(QWidget *parent)
    : QMainWindow(parent), ui(new Ui::MainWindow) {
  ui->setupUi(this);
  setupPaletteReductionOptions();
}

MainWindow::~MainWindow() { delete ui; }

#ifndef QT_NO_CONTEXTMENU
void MainWindow::contextMenuEvent(QContextMenuEvent *event) {
  QMenu menu(this);
  menu.exec(event->globalPos());
}
#endif // QT_NO_CONTEXTMENU

PaletteReductionBpp MainWindow::getPaletteSize() const {
  const auto currentItem = ui->paletteReductionOptions->currentData();
  if (currentItem.isNull() || !currentItem.isValid()) {
    return PaletteReductionBpp::None;
  }
  return currentItem.value<PaletteReductionBpp>();
}

std::vector<tilegen::Input>
MainWindow::getInputs(const std::set<int> &paletteIndexes) const {
  std::vector<tilegen::Input> inputs;
  for (int row = 0; row < ui->fileList->count(); ++row) {
    const auto id =
        ui->fileList->item(row)->data(Qt::UserRole).value<InputImageId>();
    const auto &image = *openedImages.at(id);
    if (!paletteIndexes.empty() &&
        !paletteIndexes.contains(image.getPaletteIndex())) {
      continue;
    }

    const auto path = image.getFileInfo().filePath();
    const auto loaded = QImageReader(path).read();
    if (loaded.isNull()) {
      throw std::runtime_error(
          QString("%1: could not read the image").arg(path).toStdString());
    }

    const auto reduction = image.getOutputPaletteReduction();
    const int size = reduction == PaletteReductionBpp::None      ? 0
                     : reduction == PaletteReductionBpp::FourBpp ? 16
                                                                 : 4;
    inputs.push_back(
        {.spec = {.path = path.toStdString(),
                  .palette =
                      "palette" + std::to_string(image.getPaletteIndex()),
                  .paletteSize = size},
         .picture = PixmapAdapter::pictureFromImage(loaded),
         .reduceColours = reduction != PaletteReductionBpp::None});
  }
  return inputs;
}

// UI Setup

void MainWindow::setupPaletteReductionOptions() const {
  ui->paletteReductionOptions->addItem(
      "1:1", QVariant::fromValue(PaletteReductionBpp::None));
  ui->paletteReductionOptions->addItem(
      "4bpp", QVariant::fromValue(PaletteReductionBpp::FourBpp));
  ui->paletteReductionOptions->addItem(
      "2bpp", QVariant::fromValue(PaletteReductionBpp::TwoBpp));
  ui->paletteReductionOptions->setCurrentIndex(0);
}

void MainWindow::setupSourceImageView(const QPixmap &scaledPixmap) const {
  auto *sourceScene = new QGraphicsScene();
  sourceScene->addPixmap(scaledPixmap);
  ui->sourceImageGraphicsView->setScene(sourceScene);
}
void MainWindow::setupTargetImageView(const QPixmap &pixmap) const {
  auto *targetScene = new QGraphicsScene();
  targetScene->addPixmap(pixmap);
  ui->targetImageGraphicsView->setScene(targetScene);
}

void MainWindow::setupPaletteView(const std::vector<SircColor> &colours) const {
  // TODO: Why can't I set this alignment in the UI?
  ui->paletteScrollLayout->setAlignment(Qt::AlignTop);
  for (auto children = ui->paletteScrollContents->findChildren<QWidget *>();
       auto *child : children) {
    child->deleteLater();
  }

  int paletteIndex = 0;
  for (const auto colour : colours) {
    auto *hWidget = new QWidget();
    hWidget->setMaximumHeight(PALLETE_VIEW_ITEM_HEIGHT);

    auto *hLayout = new QHBoxLayout();
    hWidget->setLayout(hLayout);

    auto *label = new QLabel(QString("%1: ").arg(paletteIndex++));
    auto *colorIndicator = new QFrame();

    auto pal = QPalette();
    pal.setColor(QPalette::Window, PixmapAdapter::colorFromSircColor(colour));
    colorIndicator->setAutoFillBackground(true);
    colorIndicator->setPalette(pal);

    hLayout->addWidget(label);
    hLayout->addWidget(colorIndicator);
    ui->paletteScrollLayout->addWidget(hWidget);
  }
}

// Shows the selected images as the chip would draw them, the first one on top
void MainWindow::loadCurrentImages() const {
  std::set<int> paletteIndexes;
  for (const auto &id : selectedImages) {
    paletteIndexes.insert(openedImages.at(id)->getPaletteIndex());
  }

  QImage preview;
  std::vector<SircColor> colours;
  ui->statusbar->clearMessage();
  try {
    if (!selectedImages.empty()) {
      const auto inputs = getInputs(paletteIndexes);
      const auto result = tilegen::generateTiles(inputs, {.name = "preview"});
      for (const auto &palette : result.palettes) {
        colours.insert(colours.end(), palette.colours.begin(),
                       palette.colours.end());
      }

      for (size_t i = inputs.size(); i-- > 0;) {
        const auto id = InputImage::generateHash(
            QFileInfo(QString::fromStdString(inputs[i].spec.path)));
        if (std::ranges::find(selectedImages, id) == selectedImages.end()) {
          continue;
        }
        const auto layer =
            PixmapAdapter::imageFromPicture(tilegen::renderPreview(result, i));
        if (preview.isNull()) {
          preview = QImage(tilegen::MAX_IMAGE_SIZE, tilegen::MAX_IMAGE_SIZE,
                           QImage::Format_ARGB32);
          preview.fill(Qt::transparent);
        }
        QPainter(&preview).drawImage(0, 0, layer);
      }
    }
  } catch (const std::exception &error) {
    ui->statusbar->showMessage(error.what());
  }

  setupTargetImageView(QPixmap::fromImage(preview));
  setupPaletteView(colours);
}

// UI Manipulation
void MainWindow::moveSelectedItems(const int offset) const {

  auto selectedItems =
      sortedSelectedItems(offset >= 0 ? Qt::SortOrder::AscendingOrder
                                      : Qt::SortOrder::DescendingOrder);
  for (QListWidgetItem *selectedItem : selectedItems) {
    if (selectedItem == nullptr) {
      continue;
    }
    const auto currentIndex = ui->fileList->indexFromItem(selectedItem);
    const auto row = currentIndex.row();
    if (const auto newRow = row + offset;
        newRow < 0 || newRow >= ui->fileList->count()) {
      return;
    }
    auto *const taken = ui->fileList->takeItem(row);
    if (taken) {
      ui->fileList->insertItem(row + offset, selectedItem);
      selectedItem->setSelected(true);
    }
  }
}

QList<QListWidgetItem *> MainWindow::sortedSelectedItems() const {
  return sortedSelectedItems(Qt::SortOrder::AscendingOrder);
}

QList<QListWidgetItem *>
MainWindow::sortedSelectedItems(Qt::SortOrder sortOrder) const {
  auto selectedItems = ui->fileList->selectedItems();
  std::ranges::sort(selectedItems, [this, sortOrder](const QListWidgetItem *a,
                                                     const QListWidgetItem *b) {
    const int rowA = ui->fileList->row(a);
    const int rowB = ui->fileList->row(b);
    return sortOrder == Qt::SortOrder::AscendingOrder ? rowA > rowB
                                                      : rowA < rowB;
  });
  return selectedItems;
}

// Menu Actions

void MainWindow::on_actionOpen_triggered() {
  auto openedSourceFilenames = QFileDialog::getOpenFileNames(
      this, tr("Open source file"), "/home",
      tr("Images (*.png *.xpm *.jpg *.gif *.tif)"));

  for (const auto &openedSourceFilename : openedSourceFilenames) {
    const auto fileInfo = QFileInfo(openedSourceFilename);
    const auto hash = InputImage::generateHash(fileInfo);
    auto *item = new QListWidgetItem(fileInfo.fileName());
    item->setData(Qt::UserRole, QVariant::fromValue(hash));
    openedImages.emplace(hash, std::make_unique<InputImage>(
                                   fileInfo, PaletteReductionBpp::None));

    ui->fileList->addItem(item);
  }
}

void MainWindow::on_actionAbout_triggered() {
  auto *aboutDialog = new AboutDialog(this);
  aboutDialog->setModal(true);
  aboutDialog->show();
}

void MainWindow::on_actionExportAsm_triggered() {
  const auto filename = QFileDialog::getSaveFileName(
      this, tr("Save file"), "/home", tr("Assembly File (*.sasm)"));
  if (filename.isEmpty()) {
    return;
  }

  const auto write = [](const QString &path, const std::string &text) {
    QFile file(path);
    if (!file.open(QIODevice::WriteOnly | QIODevice::Truncate) ||
        file.write(text.data(), static_cast<qint64>(text.size())) < 0) {
      throw std::runtime_error(
          QString("%1: %2").arg(path, file.errorString()).toStdString());
    }
  };

  try {
    const auto result = tilegen::generateTiles(
        getInputs({}),
        {.name = tilegen::identifierFromPath(filename.toStdString())});
    const QFileInfo output(filename);
    write(filename, tilegen::toAsm(result));
    write(output.dir().filePath(output.completeBaseName() + ".sinc"),
          tilegen::toInclude(result));
  } catch (const std::exception &error) {
    QMessageBox::warning(this, tr("Export failed"), error.what());
  }
}

// Input Image Configuration

void MainWindow::on_fileList_itemSelectionChanged() {
  selectedImages.clear();
  auto selectedItems = sortedSelectedItems();
  for (const auto &selectedItem : selectedItems) {
    if (selectedItem == nullptr) {
      continue;
    }
    selectedImages.push_back(
        selectedItem->data(Qt::UserRole).value<InputImageId>());
  }
  loadCurrentImages();
}

void MainWindow::on_paletteReductionOptions_currentIndexChanged(
    [[maybe_unused]] int index) const {
  const auto selectedBpp = getPaletteSize();

  for (const auto &openedImageId : selectedImages) {
    openedImages.at(openedImageId)->setOutputPaletteReduction(selectedBpp);
  }
  loadCurrentImages();
}

void MainWindow::on_paletteIndexSelection_valueChanged(int value) const {
  for (const auto &openedImageId : selectedImages) {
    openedImages.at(openedImageId)->setPaletteIndex(value);
  }
  loadCurrentImages();
}

void MainWindow::on_moveFileListSelectionUp_clicked() const {
  moveSelectedItems(-1);
}

void MainWindow::on_moveFileListSelectionDown_clicked() const {
  moveSelectedItems(1);
}
