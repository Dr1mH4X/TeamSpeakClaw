import React, { useEffect, useId, useRef, useState } from 'react';
import type { TomlParseError } from '../../lib/tomlCodec';
import styles from '../../pages/config.module.css';
import type { ConfigCopy } from './i18n';
import { AlertCircleIcon, CloseIcon, UploadIcon } from './icons';

interface ImportTomlModalProps {
  open: boolean;
  filename: string;
  copy: ConfigCopy;
  onClose: () => void;
  onSubmit: (source: string) => TomlParseError | null;
}

export function ImportTomlModal({
  open,
  filename,
  copy,
  onClose,
  onSubmit,
}: ImportTomlModalProps) {
  const [source, setSource] = useState('');
  const [pickedFileName, setPickedFileName] = useState('');
  const [error, setError] = useState<string | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const titleId = useId();
  const textareaId = useId();

  useEffect(() => {
    if (!open) {
      return;
    }
    setSource('');
    setPickedFileName('');
    setError(null);
    const frame = requestAnimationFrame(() => {
      textareaRef.current?.focus();
    });
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [open, onClose]);

  if (!open) {
    return null;
  }

  const handleFileChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) {
      return;
    }
    setPickedFileName(file.name);
    setError(null);
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === 'string') {
        setSource(reader.result);
      }
    };
    reader.readAsText(file);
  };

  const handleApply = () => {
    if (source.trim().length === 0) {
      setError(copy.importModal.emptyError);
      return;
    }
    const parseErr = onSubmit(source);
    if (parseErr) {
      setError(
        `${copy.importModal.parseErrorPrefix(parseErr.line)}: ${parseErr.message}`,
      );
      return;
    }
    onClose();
  };

  return (
    <div
      className={styles.modalBackdrop}
      onClick={(e) => {
        if (e.target === e.currentTarget) {
          onClose();
        }
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className={styles.modalDialog}
      >
        <div className={styles.modalHeader}>
          <h2 id={titleId} className={styles.modalTitle}>
            {copy.importModal.title(filename)}
          </h2>
          <button
            type="button"
            className={styles.iconBtn}
            aria-label={copy.importModal.closeAria}
            onClick={onClose}
          >
            <CloseIcon size={16} />
          </button>
        </div>

        <div className={styles.modalBody}>
          <div className={styles.filePickerRow}>
            <input
              ref={fileInputRef}
              type="file"
              accept=".toml,text/plain"
              className={styles.hiddenFileInput}
              onChange={handleFileChange}
            />
            <button
              type="button"
              className={`${styles.btnSecondary} ${styles.btnSmall}`}
              onClick={() => fileInputRef.current?.click()}
            >
              <UploadIcon size={14} />
              <span>{copy.importModal.chooseFile}</span>
            </button>
            {pickedFileName ? (
              <span className={styles.fileNameHint}>{pickedFileName}</span>
            ) : null}
          </div>

          <div className={styles.field}>
            <label htmlFor={textareaId} className={styles.fieldLabel}>
              {copy.importModal.pasteLabel}
            </label>
            <textarea
              id={textareaId}
              ref={textareaRef}
              value={source}
              onChange={(e) => {
                setSource(e.target.value);
                if (error) {
                  setError(null);
                }
              }}
              placeholder={copy.importModal.pastePlaceholder}
              spellCheck={false}
              className={styles.modalTextarea}
            />
          </div>

          {error ? (
            <div role="alert" className={styles.modalError}>
              <span className={styles.fieldIssueIcon}>
                <AlertCircleIcon size={15} />
              </span>
              <span>{error}</span>
            </div>
          ) : null}
        </div>

        <div className={styles.modalFooter}>
          <button
            type="button"
            className={styles.btnGhost}
            onClick={onClose}
          >
            {copy.importModal.cancelBtn}
          </button>
          <button
            type="button"
            className={styles.btnPrimary}
            onClick={handleApply}
          >
            {copy.importModal.applyBtn}
          </button>
        </div>
      </div>
    </div>
  );
}
